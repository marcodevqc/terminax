use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use zeroize::Zeroizing;

use super::*;
use crate::flow::Flow;
use crate::profile::Login;
use crate::session::{Event, Size, TerminalSession};
use crate::ssh::fixture::{self, Fixture, PASSWORD, USER};
use crate::ssh::{self, Connected, Hop, KnownHost, Options, Target};

/// Log in to `f` with its password; shell output goes to the returned receiver.
pub(crate) fn login(f: &Fixture) -> (Connected, Receiver<Event>) {
    let (tx, rx) = mpsc::channel();
    let opts = Options {
        route: Default::default(),
        hops: vec![Hop {
            target: Target {
                host: "127.0.0.1".into(),
                port: f.addr.port(),
                user: USER.into(),
            },
            known: Some(KnownHost {
                host: "127.0.0.1".into(),
                port: f.addr.port(),
                key: ssh::openssh_line(&f.key),
            }),
            methods: vec![Login::Password],
            password: Some(Zeroizing::new(PASSWORD.into())),
            key: None,
        }],
        agent_socket: None,
        prompter: Arc::new(|_| Box::pin(async { None })),
        size: Size { cols: 80, rows: 24 },
        flow: Arc::new(Flow::default()),
        x11: None,
    };
    let c = ssh::runtime()
        .block_on(ssh::connect(opts, |_| {}, move |e| drop(tx.send(e))))
        .unwrap_or_else(|e| panic!("login: {e:?}"));
    (c, rx)
}

pub(crate) fn block<T>(f: impl Future<Output = T>) -> T {
    ssh::runtime().block_on(f)
}

/// A fixture with SFTP, logged in, and the SFTP Session.
pub(crate) fn sftp(seed: u8) -> (Fixture, Connected, SftpSession) {
    let f = fixture::start(seed);
    let (c, _) = login(&f);
    let s = block(open(&c.link)).expect("sftp");
    (f, c, s)
}

fn root(f: &Fixture) -> &std::path::Path {
    f.root.as_deref().unwrap()
}

fn list_all(s: &SftpSession, dir: &[u8]) -> FsResult<Vec<Entry>> {
    let mut all = Vec::new();
    block(s.list(dir, &mut |b| all.extend(b)))?;
    all.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(all)
}

#[test]
fn lists_stats_and_resolves_paths() {
    let (f, _c, s) = sftp(40);
    fs::write(root(&f).join("a.txt"), b"hello").unwrap();
    fs::create_dir(root(&f).join("dir")).unwrap();
    std::os::unix::fs::symlink("a.txt", root(&f).join("ln")).unwrap();

    let all = list_all(&s, b"/").unwrap();
    let summary: Vec<_> = all
        .iter()
        .map(|e| (e.name.as_slice(), e.kind, e.target.as_deref()))
        .collect();
    assert_eq!(
        summary,
        [
            (&b"a.txt"[..], Kind::File, None),
            (b"dir", Kind::Dir, None),
            (b"ln", Kind::Link, Some(&b"a.txt"[..])),
        ]
    );
    assert_eq!(all[0].size, 5);
    assert!(all[0].modified.is_some() && all[0].mode.is_some());

    // A link is reported as a link; following it is a separate, explicit step.
    assert_eq!(block(s.stat(b"/ln", false)).unwrap().kind, Kind::Link);
    let followed = block(s.stat(b"/ln", true)).unwrap();
    assert_eq!((followed.kind, followed.size), (Kind::File, 5));

    assert_eq!(block(s.realpath(b".")).unwrap(), b"/");
    assert_eq!(block(s.realpath(b"/dir/../dir/.")).unwrap(), b"/dir");
}

#[test]
fn rename_remove_mkdir_and_chmod() {
    let (f, _c, s) = sftp(41);
    let r = root(&f);
    fs::write(r.join("a.txt"), b"one").unwrap();
    fs::write(r.join("b.txt"), b"two").unwrap();

    block(s.mkdir(b"/new")).unwrap();
    let again = block(s.mkdir(b"/new")).unwrap_err();
    assert_eq!(again.reason, Reason::Exists);
    assert_eq!(again.to_string(), "/new already exists");

    let clash = block(s.rename(b"/a.txt", b"/b.txt", false)).unwrap_err();
    assert_eq!(clash.reason, Reason::Exists);
    block(s.rename(b"/a.txt", b"/b.txt", true)).unwrap();
    assert_eq!(fs::read(r.join("b.txt")).unwrap(), b"one");
    block(s.rename(b"/b.txt", b"/new/c.txt", false)).unwrap();

    block(s.chmod(b"/new/c.txt", 0o640)).unwrap();
    assert_eq!(
        block(s.stat(b"/new/c.txt", true)).unwrap().mode,
        Some(0o640)
    );
    block(s.set_modified(b"/new/c.txt", 1_600_000_000)).unwrap();
    assert_eq!(
        block(s.stat(b"/new/c.txt", true)).unwrap().modified,
        Some(1_600_000_000)
    );

    block(s.remove_file(b"/new/c.txt")).unwrap();
    block(s.remove_dir(b"/new")).unwrap();
    assert!(list_all(&s, b"/").unwrap().is_empty());
}

#[test]
fn missing_paths_and_denied_folders_say_so() {
    let (f, _c, s) = sftp(42);
    let missing = block(s.stat(b"/nope/x", true)).unwrap_err();
    assert_eq!(missing.reason, Reason::NotFound);
    assert_eq!(missing.path, b"/nope/x");
    assert_eq!(
        block(s.remove_file(b"/nope")).unwrap_err().reason,
        Reason::NotFound
    );
    assert_eq!(list_all(&s, b"/nope").unwrap_err().reason, Reason::NotFound);

    let locked = root(&f).join("locked");
    fs::create_dir(&locked).unwrap();
    fs::write(locked.join("secret"), b"x").unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    let denied = list_all(&s, b"/locked").unwrap_err();
    let read = block(s.open_read(b"/locked/secret")).err();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(denied.reason, Reason::PermissionDenied);
    assert_eq!(denied.to_string(), "Permission denied on /locked");
    assert_eq!(read.unwrap().reason, Reason::PermissionDenied);
    let json = serde_json::to_value(&denied).unwrap();
    assert_eq!(json["kind"], "permission-denied");
    assert_eq!(json["path"], "/locked");
}

#[test]
fn odd_names_round_trip_unchanged() {
    let (f, _c, s) = sftp(43);
    let names: [&[u8]; 4] = [
        b"\xff\xfe-not-utf8.bin",
        b"line\nbreak",
        b"-rf",
        "\u{10FF41}x".as_bytes(),
    ];
    for n in names {
        // Through the UI's form and back, as the File Panel does.
        let path = path_from_ui(&path_to_ui(&join(b"/", n)));
        assert_eq!(path, join(b"/", n));
        let file = block(s.open_write(&path, true)).unwrap();
        block(s.write(&file, 0, n.to_vec())).unwrap();
        block(s.close(file)).unwrap();
    }
    let on_disk: Vec<Vec<u8>> = {
        let mut v: Vec<_> = fs::read_dir(root(&f))
            .unwrap()
            .map(|e| e.unwrap().file_name().as_bytes().to_vec())
            .collect();
        v.sort();
        v
    };
    let mut want: Vec<Vec<u8>> = names.iter().map(|n| n.to_vec()).collect();
    want.sort();
    assert_eq!(on_disk, want);
    let listed: Vec<Vec<u8>> = list_all(&s, b"/")
        .unwrap()
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(listed, want);
    for n in names {
        let file = block(s.open_read(&join(b"/", n))).unwrap();
        assert_eq!(block(s.read(&file, 0, 1024)).unwrap(), n);
    }
}

#[test]
fn reads_and_writes_at_offsets() {
    let (f, _c, s) = sftp(44);
    let file = block(s.open_write(b"/big", true)).unwrap();
    let chunk = s.chunk();
    assert!(chunk >= 32 * 1024);
    block(s.write(&file, u64::from(chunk), b"tail".to_vec())).unwrap();
    block(s.write(&file, 0, vec![7; chunk as usize])).unwrap();
    block(s.close(file)).unwrap();
    assert_eq!(
        fs::metadata(root(&f).join("big")).unwrap().len(),
        u64::from(chunk) + 4
    );
    let file = block(s.open_read(b"/big")).unwrap();
    assert_eq!(
        block(s.read(&file, u64::from(chunk), 100)).unwrap(),
        b"tail"
    );
    assert!(
        block(s.read(&file, u64::from(chunk) + 4, 100))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_big_folder_arrives_in_batches_first_one_at_once() {
    let (f, _c, s) = sftp(45);
    let dir = root(&f).join("many");
    fs::create_dir(&dir).unwrap();
    for i in 0..50_000 {
        fs::File::create(dir.join(format!("f{i:05}"))).unwrap();
    }
    let start = Instant::now();
    let first = Mutex::new(None);
    let mut sizes = Vec::new();
    block(s.list(b"/many", &mut |b| {
        first.lock().unwrap().get_or_insert(start.elapsed());
        sizes.push(b.len());
    }))
    .unwrap();
    let total = start.elapsed();
    assert_eq!(sizes.iter().sum::<usize>(), 50_000);
    assert!(sizes.len() > 10, "streamed, not one batch: {sizes:?}");
    assert!(sizes[0] <= 100, "the first batch is one server reply");
    // The 200 ms budget is held against a real server in tests/interop.rs; here 50,000 files
    // were just created while other tests run in parallel, so only a generous bound is fair.
    let first = first.into_inner().unwrap().unwrap();
    assert!(
        first < Duration::from_secs(1),
        "first batch after {first:?}"
    );
    assert!(total < Duration::from_secs(10), "listed in {total:?}");
}

#[test]
fn a_server_without_sftp_says_so_and_the_shell_keeps_working() {
    let f = fixture::start_with(46, false);
    let (mut c, rx) = login(&f);
    let err = block(open(&c.link)).err().expect("no SFTP");
    assert_eq!(err.reason, Reason::NoSftp);
    assert_eq!(err.to_string(), "This server does not offer SFTP");
    c.session.write(b"still here").unwrap();
    let end = Instant::now() + Duration::from_secs(5);
    let mut out = String::new();
    while !out.contains("still here") && Instant::now() < end {
        if let Ok(Event::Data(d)) = rx.recv_timeout(Duration::from_millis(50)) {
            out.push_str(&String::from_utf8_lossy(&d));
        }
    }
    assert!(out.contains("still here"), "{out:?}");
}

#[test]
fn sftp_ends_with_its_ssh_session() {
    let (_f, mut c, s) = sftp(47);
    list_all(&s, b"/").unwrap();
    c.session.close();
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        match list_all(&s, b"/") {
            Err(e) => {
                assert_eq!(e.reason, Reason::ConnectionLost);
                break;
            }
            Ok(_) if Instant::now() < end => std::thread::sleep(Duration::from_millis(20)),
            Ok(_) => panic!("SFTP outlived its Session"),
        }
    }
}

#[test]
fn ui_paths_are_lossless_and_plain_when_utf8() {
    assert_eq!(
        path_to_ui(b"/home/al ice/notes.txt"),
        "/home/al ice/notes.txt"
    );
    for b in [
        &b"\xff"[..],
        b"a\xc3",
        "\u{10FF00}".as_bytes(),
        "é/\u{10FFFF}".as_bytes(),
        b"",
    ] {
        assert_eq!(path_from_ui(&path_to_ui(b)), b, "{b:?}");
    }
    assert_eq!(basename(b"/a/b/"), b"b");
    assert_eq!(basename(b"/"), b"/");
    assert_eq!(join(b"/", b"x"), b"/x");
    assert_eq!(join(b"/a", b"x"), b"/a/x");
}

#[test]
fn a_folder_is_counted_then_removed_with_what_stayed_reported() {
    let (f, _c, s) = sftp(47);
    let r = root(&f);
    fs::create_dir_all(r.join("tree/a/b")).unwrap();
    fs::write(r.join("tree/one.txt"), b"1").unwrap();
    fs::write(r.join("tree/a/b/two.txt"), b"2").unwrap();
    fs::create_dir(r.join("outside")).unwrap();
    fs::write(r.join("outside/keep.txt"), b"k").unwrap();
    std::os::unix::fs::symlink(r.join("outside"), r.join("tree/link")).unwrap();
    // A folder it may not empty.
    fs::create_dir(r.join("tree/locked")).unwrap();
    fs::write(r.join("tree/locked/stuck.txt"), b"s").unwrap();
    let mut p = fs::metadata(r.join("tree/locked")).unwrap().permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut p, 0o555);
    fs::set_permissions(r.join("tree/locked"), p).unwrap();

    // one.txt, a, a/b, a/b/two.txt, link, locked, locked/stuck.txt
    assert_eq!(block(count(&s, b"/tree", 100)).unwrap(), Some(7));
    assert_eq!(
        block(count(&s, b"/tree", 3)).unwrap(),
        None,
        "over the limit"
    );

    let left = block(remove_tree(&s, b"/tree"));
    let left: Vec<String> = left.iter().map(|e| e.to_string()).collect();
    // The stuck file, then the two folders that could not be emptied.
    assert_eq!(left.len(), 3, "{left:?}");
    assert!(left[0].contains("/tree/locked/stuck.txt"), "{left:?}");
    assert!(
        left[1].contains("/tree/locked") && left[2].ends_with("/tree"),
        "{left:?}"
    );
    assert!(
        r.join("outside/keep.txt").exists(),
        "links are not followed"
    );
    std::os::unix::fs::symlink(r.join("outside"), r.join("to-outside")).unwrap();
    assert!(block(remove_tree(&s, b"/to-outside")).is_empty());
    assert!(
        fs::symlink_metadata(r.join("to-outside")).is_err(),
        "the link itself goes"
    );
    assert!(
        r.join("outside/keep.txt").exists(),
        "a link given as the folder is not followed"
    );
    assert!(!r.join("tree/a").exists() && !r.join("tree/one.txt").exists());

    let mut p = fs::metadata(r.join("tree/locked")).unwrap().permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut p, 0o755);
    fs::set_permissions(r.join("tree/locked"), p).unwrap();
}
