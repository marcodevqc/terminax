//! FTP interop: `terminax-core` against vsftpd (plain, explicit and implicit TLS; LIST only)
//! and ProFTPD (MLSD, explicit TLS) in containers. Run with `scripts/conformance/ftp-interop.sh`,
//! which starts them and sets `TERMINAX_INTEROP=1`; without it every test returns at once.
//! The servers name their container address in PASV replies, so every listing and transfer
//! here also proves that address is ignored for the control connection's (ADR 0010).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use terminax_core::ftp::{self, FtpSession, Security, Target};
use terminax_core::sftp::{Entry, FileSession, FsError, Kind, Reason};
use terminax_core::ssh::{self, Failure, TLS_PREFIX};
use terminax_core::transfer::{Direction, PART, Queue, Request, Resolve, State};
use zeroize::Zeroizing;

const PLAIN: u16 = 2121;
const EXPLICIT: u16 = 2122;
const IMPLICIT: u16 = 2990;
const PROFTPD: u16 = 2123;

fn enabled() -> bool {
    let on = std::env::var_os("TERMINAX_INTEROP").is_some();
    if !on {
        eprintln!("skipped: run scripts/conformance/ftp-interop.sh");
    }
    on
}

fn block<T>(f: impl std::future::Future<Output = T>) -> T {
    ssh::runtime().block_on(f)
}

fn target(port: u16, security: Security, user: Option<&str>, known: Option<String>) -> Target {
    Target {
        host: "127.0.0.1".into(),
        port,
        security,
        user: user.map(Into::into),
        password: Zeroizing::new("interop-pw".into()),
        known,
        via: Default::default(),
    }
}

/// Logs in as dave, trusting the certificate on first sight.
fn dave(port: u16, security: Security) -> FtpSession {
    match block(ftp::connect(target(port, security, Some("dave"), None))) {
        Ok(s) => s,
        Err(Failure::UnknownHost { key, .. }) => block(ftp::connect(target(
            port,
            security,
            Some("dave"),
            Some(key),
        )))
        .unwrap(),
        Err(e) => panic!("{e}"),
    }
}

fn list(s: &FtpSession, dir: &[u8]) -> Result<Vec<Entry>, FsError> {
    let mut out = Vec::new();
    block(s.list(dir, &mut |b| out.extend(b)))?;
    Ok(out)
}

fn find<'a>(v: &'a [Entry], name: &[u8]) -> &'a Entry {
    v.iter()
        .find(|e| e.name == name)
        .unwrap_or_else(|| panic!("{} not listed", String::from_utf8_lossy(name)))
}

#[test]
fn vsftpd_lists_and_edits_over_list() {
    if !enabled() {
        return;
    }
    let s = dave(PLAIN, Security::None);
    assert_eq!(s.can_chmod(), Some(true), "SITE HELP lists CHMOD");
    assert_eq!(block(s.realpath(b".")).unwrap(), b"/home/dave");
    let v = list(&s, b"/home/dave").unwrap();
    assert_eq!(find(&v, b"sub").kind, Kind::Dir);
    assert_eq!(find(&v, b".dotfile").kind, Kind::File);
    let l = find(&v, b"link");
    assert_eq!(
        (l.kind, l.target.as_deref()),
        (Kind::Link, Some(&b"sub"[..]))
    );
    assert_eq!(
        find(&v, b"caf\xe9.txt").size,
        1,
        "a name that is not UTF-8 stays bytes"
    );
    edits(&s, b"/home/dave/edits-plain");
    removing_a_link_keeps_its_target(&s);
    a_write_only_folder_never_hides_a_file(&s);
    a_forgotten_password_opens_no_more_connections(s);
}

/// After the Vault locks: the connection already open still answers, a new one is refused.
fn a_forgotten_password_opens_no_more_connections(s: FtpSession) {
    s.forget_password();
    let (mut a, mut b) = (Vec::new(), Vec::new());
    let (mut fa, mut fb) = (|v: Vec<Entry>| a.extend(v), |v: Vec<Entry>| b.extend(v));
    // Both at once: the first takes the idle connection, the second must dial.
    let (one, two) = block(async {
        futures::join!(
            s.list(b"/home/dave", &mut fa),
            s.list(b"/home/dave", &mut fb)
        )
    });
    assert!(one.is_ok());
    assert_eq!(two.unwrap_err().reason, Reason::ConnectionLost);
}

/// A folder dave may write into but not list (vsftpd shows it as empty): an existing file is
/// still found, so an upload over it asks first instead of overwriting.
fn a_write_only_folder_never_hides_a_file(s: &FtpSession) {
    in_vsftpd(
        "rm -rf /home/dave/dropbox && mkdir -m 0733 /home/dave/dropbox && echo x > /home/dave/dropbox/there \
         && chown -R dave:dave /home/dave/dropbox && chmod 0333 /home/dave/dropbox",
    );
    assert!(list(s, b"/home/dave/dropbox").map_or(true, |v| v.is_empty()));
    assert_eq!(
        block(s.stat(b"/home/dave/dropbox/there", false))
            .unwrap()
            .kind,
        Kind::File
    );
    assert_eq!(
        block(s.open_write(b"/home/dave/dropbox/there", true))
            .err()
            .map(|e| e.reason),
        Some(Reason::Exists)
    );
    in_vsftpd("rm -rf /home/dave/dropbox");
}

/// A shell command in the vsftpd container (FTP cannot make links).
fn in_vsftpd(sh: &str) {
    let out = std::process::Command::new("docker")
        .args([
            "compose",
            "-f",
            "../../scripts/conformance/ftp/compose.yaml",
        ])
        .args(["exec", "-T", "vsftpd", "sh", "-c", sh])
        .output()
        .expect("docker");
    assert!(
        out.status.success(),
        "{sh}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// `remove_tree` on a link to a folder removes the link, never what is inside the folder.
fn removing_a_link_keeps_its_target(s: &FtpSession) {
    in_vsftpd(
        "rm -f /home/dave/doomed && ln -s sub /home/dave/doomed && chown -h dave:dave /home/dave/doomed",
    );
    let (d, keep) = (&b"/home/dave/keep"[..], &b"/home/dave/keep/precious"[..]);
    let _ = block(terminax_core::sftp::remove_tree(s, d));
    block(s.mkdir(d)).unwrap();
    let f = block(s.open_write(keep, true)).unwrap();
    block(s.close(f)).unwrap();
    assert_eq!(
        block(s.stat(b"/home/dave/doomed", false)).unwrap().kind,
        Kind::Link
    );
    assert_eq!(
        block(s.stat(b"/home/dave/doomed", true)).unwrap().kind,
        Kind::Dir
    );
    let f = block(s.open_write(b"/home/dave/sub/inside", true)).unwrap();
    block(s.close(f)).unwrap();
    let left = block(terminax_core::sftp::remove_tree(s, b"/home/dave/doomed"));
    // vsftpd will not DELE a link to a folder; either way the folder's contents survive.
    let _ = left;
    assert_eq!(
        block(s.stat(b"/home/dave/sub/inside", false)).unwrap().kind,
        Kind::File
    );
    block(s.remove_file(b"/home/dave/sub/inside")).unwrap();
    assert!(block(terminax_core::sftp::remove_tree(s, d)).is_empty());
}

fn edits(s: &FtpSession, d: &[u8]) {
    let _ = block(terminax_core::sftp::remove_tree(s, d));
    block(s.mkdir(d)).unwrap();
    assert_eq!(block(s.stat(d, true)).unwrap().kind, Kind::Dir);
    let a = [d, b"/a.txt"].concat();
    let b = [d, b"/b.txt"].concat();
    let f = block(s.open_write(&a, true)).unwrap();
    block(s.write(&f, 0, b"hello".to_vec())).unwrap();
    block(s.close(f)).unwrap();
    assert_eq!(
        block(s.open_write(&a, true)).err().map(|e| e.reason),
        Some(Reason::Exists)
    );
    assert_eq!(block(s.stat(&a, false)).unwrap().size, 5);
    block(s.rename(&a, &b, false)).unwrap();
    assert_eq!(
        block(s.stat(&a, false)).unwrap_err().reason,
        Reason::NotFound
    );
    let r = block(s.open_read(&b)).unwrap();
    assert_eq!(block(s.read(&r, 1, 100)).unwrap(), b"ello");
    block(s.close(r)).unwrap();
    block(s.chmod(&b, 0o600)).unwrap();
    block(s.remove_file(&b)).unwrap();
    block(s.remove_dir(d)).unwrap();
    // vsftpd refuses with a bare 550, ProFTPD says "Permission denied".
    assert!(matches!(
        block(s.mkdir(b"/etc/terminax-nope")).unwrap_err().reason,
        Reason::PermissionDenied | Reason::Other(_)
    ));
}

#[test]
fn proftpd_lists_and_edits_over_mlsd() {
    if !enabled() {
        return;
    }
    let s = dave(PROFTPD, Security::Explicit);
    assert_eq!(s.can_chmod(), Some(true), "SITE HELP lists CHMOD");
    let v = list(&s, b"/home/dave").unwrap();
    assert_eq!(find(&v, b"sub").kind, Kind::Dir);
    assert_eq!(find(&v, b".dotfile").size, 7);
    assert_eq!(find(&v, b"caf\xe9.txt").size, 1);
    assert!(v.iter().all(|e| e.name != b"." && e.name != b".."));
    edits(&s, b"/home/dave/edits-mlsd");
    // MFMT
    let p = b"/home/dave/when.txt";
    let _ = block(s.remove_file(p));
    let f = block(s.open_write(p, true)).unwrap();
    block(s.close(f)).unwrap();
    block(s.set_modified(p, 1_700_000_000)).unwrap();
    assert_eq!(
        block(s.stat(p, false)).unwrap().modified,
        Some(1_700_000_000)
    );
    block(s.remove_file(p)).unwrap();
}

#[test]
fn anonymous_login() {
    if !enabled() {
        return;
    }
    let s = block(ftp::connect(target(PLAIN, Security::None, None, None))).unwrap();
    assert_eq!(
        s.can_chmod(),
        Some(false),
        "vsftpd refuses SITE to anonymous users"
    );
    let v = list(&s, b"/").unwrap();
    assert_eq!(find(&v, b"readme.txt").size, 16);
}

#[test]
fn wrong_password_is_an_auth_failure() {
    if !enabled() {
        return;
    }
    let mut t = target(PLAIN, Security::None, Some("dave"), None);
    t.password = Zeroizing::new("nope".into());
    assert!(matches!(
        block(ftp::connect(t)),
        Err(Failure::AuthFailed { .. })
    ));
}

#[test]
fn certificates_are_trusted_like_host_keys() {
    if !enabled() {
        return;
    }
    for (port, sec) in [
        (EXPLICIT, Security::Explicit),
        (IMPLICIT, Security::Implicit),
    ] {
        let r = block(ftp::connect(target(port, sec, Some("dave"), None)));
        let Err(Failure::UnknownHost {
            key, fingerprint, ..
        }) = r
        else {
            panic!("an unknown certificate must be asked about: {:?}", r.err());
        };
        assert!(key.starts_with(TLS_PREFIX));
        assert_eq!(fingerprint.len(), 32 * 3 - 1);
        block(ftp::connect(target(
            port,
            sec,
            Some("dave"),
            Some(key.clone()),
        )))
        .unwrap();
        let other = format!("{TLS_PREFIX}{}", "0".repeat(64));
        let r = block(ftp::connect(target(port, sec, Some("dave"), Some(other))));
        assert!(
            matches!(r, Err(Failure::ChangedHost { .. })),
            "{:?}",
            r.err()
        );
    }
}

/// Until `id` is done; with `pause_at`, it must really pause once part-way, so it resumes.
fn wait(q: &Queue<FtpSession>, id: u64, pause_at: Option<u64>) {
    let start = Instant::now();
    let (mut asked, mut paused) = (pause_at.is_none(), pause_at.is_none());
    loop {
        let v = q.list().into_iter().find(|v| v.id == id).unwrap();
        match v.state {
            State::Done => {
                assert!(paused, "finished before it could be paused");
                return;
            }
            State::Failed { reason } => panic!("failed: {reason}"),
            State::Running if !asked && v.done >= pause_at.unwrap() => {
                q.pause(id);
                asked = true;
            }
            State::Paused => {
                paused = true;
                q.resume(id);
            }
            _ => {}
        }
        assert!(
            start.elapsed() < Duration::from_secs(120),
            "too slow: {v:?}"
        );
        std::thread::sleep(Duration::from_micros(200));
    }
}

fn tree(root: &Path) {
    std::fs::create_dir_all(root.join("nested/deeper")).unwrap();
    // Big enough that a loopback transfer is still running when the test pauses it.
    let mut big = vec![0u8; 64 << 20];
    for (i, b) in big.iter_mut().enumerate() {
        *b = (i * 7919 % 251) as u8;
    }
    std::fs::write(root.join("big.bin"), &big).unwrap();
    std::fs::write(root.join("empty"), b"").unwrap();
    std::fs::write(root.join("nested/deeper/x.txt"), b"x").unwrap();
}

fn same(a: &Path, b: &Path) {
    for rel in ["big.bin", "empty", "nested/deeper/x.txt"] {
        assert_eq!(
            std::fs::read(a.join(rel)).unwrap(),
            std::fs::read(b.join(rel)).unwrap(),
            "{rel}"
        );
    }
}

fn round_trip(port: u16, sec: Security) {
    let s = Arc::new(dave(port, sec));
    let remote = format!("/home/dave/rt-{port}");
    let _ = block(terminax_core::sftp::remove_tree(&*s, remote.as_bytes()));
    block(s.mkdir(remote.as_bytes())).unwrap();
    let base: PathBuf =
        std::env::temp_dir().join(format!("terminax-ftp-{port}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let (src, back) = (base.join("up/t"), base.join("down"));
    tree(&src);
    std::fs::create_dir_all(&back).unwrap();

    let q: Queue<FtpSession> = Queue::new(|_| {});
    q.attach("dave", s.clone(), "dave@ftp");
    let req = |direction, remote: &[u8], local: PathBuf| Request {
        group: "dave".into(),
        session: "dave@ftp".into(),
        profile: None,
        direction,
        remote: remote.to_vec(),
        local,
    };
    // Paused part-way, so each direction also resumes: APPE up, REST down.
    let up = q.add(req(Direction::Upload, remote.as_bytes(), src.clone()));
    wait(&q, up, Some(1 << 20));
    let down = q.add(req(
        Direction::Download,
        format!("{remote}/t").as_bytes(),
        back.clone(),
    ));
    wait(&q, down, Some(1 << 20));
    same(&src, &back.join("t"));
    let v = list(&s, format!("{remote}/t").as_bytes()).unwrap();
    assert!(v.iter().all(|e| !e.name.ends_with(b".terminax-part")));
    assert!(block(terminax_core::sftp::remove_tree(&*s, remote.as_bytes())).is_empty());
    std::fs::remove_dir_all(&base).unwrap();
}

#[test]
fn transfers_plain_vsftpd() {
    if enabled() {
        round_trip(PLAIN, Security::None);
    }
}

#[test]
fn transfers_explicit_tls_vsftpd() {
    if enabled() {
        round_trip(EXPLICIT, Security::Explicit);
    }
}

#[test]
fn transfers_implicit_tls_vsftpd() {
    if enabled() {
        round_trip(IMPLICIT, Security::Implicit);
    }
}

/// APPE refused (`<Limit APPE>` in this folder): a paused upload starts over.
#[test]
fn an_upload_proftpd_cannot_resume_starts_over() {
    if !enabled() {
        return;
    }
    let s = Arc::new(dave(PROFTPD, Security::Explicit));
    // Made by setup.sh: ProFTPD applies its <Directory> only to folders there at startup.
    let remote = b"/home/dave/norestart";
    let base = std::env::temp_dir().join(format!("terminax-ftp-nr-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    tree(&base);
    let q: Queue<FtpSession> = Queue::new(|_| {});
    q.attach("dave", s.clone(), "dave@ftp");
    let up = q.add(Request {
        group: "dave".into(),
        session: "dave@ftp".into(),
        profile: None,
        direction: Direction::Upload,
        remote: remote.to_vec(),
        local: base.join("big.bin"),
    });
    wait(&q, up, Some(1 << 20));
    let t = q.get(up).unwrap();
    assert_eq!(
        t.note.as_deref(),
        Some("This server cannot resume uploads, so big.bin started over")
    );
    let v = list(&s, remote).unwrap();
    assert_eq!(find(&v, b"big.bin").size, 64 << 20);
    assert!(v.iter().all(|e| !e.name.ends_with(b".terminax-part")));
    block(s.remove_file(b"/home/dave/norestart/big.bin")).unwrap();
    std::fs::remove_dir_all(&base).unwrap();
}

#[test]
fn transfers_explicit_tls_proftpd() {
    if enabled() {
        round_trip(PROFTPD, Security::Explicit);
    }
}

/// Polls `q` until `id` is in a state `ok` accepts.
fn until(q: &Queue<FtpSession>, id: u64, what: &str, ok: impl Fn(&State) -> bool) -> State {
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        let st = q.get(id).unwrap().state;
        if ok(&st) {
            return st;
        }
        assert!(!matches!(st, State::Failed { .. }), "never {what}: {st:?}");
        assert!(Instant::now() < end, "never {what}: {st:?}");
        std::thread::sleep(Duration::from_micros(200));
    }
}

/// Cancel, conflicts and hostile names over a real FTP server, as the engine tests do over SFTP.
#[test]
fn transfers_cancel_ask_and_keep_hostile_names_local() {
    if !enabled() {
        return;
    }
    let s = Arc::new(dave(PLAIN, Security::None));
    let q: Queue<FtpSession> = Queue::new(|_| {});
    q.attach("dave", s.clone(), "dave@ftp");
    let req = |direction, remote: &[u8], local: PathBuf| {
        q.add(Request {
            group: "dave".into(),
            session: "dave@ftp".into(),
            profile: None,
            direction,
            remote: remote.to_vec(),
            local,
        })
    };
    let base = std::env::temp_dir().join(format!("terminax-ftp-q-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let remote = b"/home/dave/q";
    let _ = block(terminax_core::sftp::remove_tree(&*s, remote));
    block(s.mkdir(remote)).unwrap();
    let names = |dir: &[u8]| {
        let mut v: Vec<Vec<u8>> = list(&s, dir).unwrap().into_iter().map(|e| e.name).collect();
        v.sort();
        v
    };

    // Hostile names a server can really hold: each lands as one safe name in the chosen folder.
    in_vsftpd(
        "mkdir /home/dave/q/hostile && cd /home/dave/q/hostile && \
         for n in '..\\escape.txt' 'C:evil.txt' CON nul.txt \"$(printf 'a\\033[31mb')\" 'trailing. .'; \
         do echo x > \"$n\"; done && chown -R dave /home/dave/q",
    );
    let into = base.join("downloads");
    std::fs::create_dir(&into).unwrap();
    let id = req(Direction::Download, b"/home/dave/q/hostile", into.clone());
    until(&q, id, "done", |s| *s == State::Done);
    let mut got: Vec<String> = std::fs::read_dir(into.join("hostile"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    got.sort();
    assert_eq!(
        got,
        [
            ".._escape.txt",
            "C_evil.txt",
            "_CON",
            "_nul.txt",
            "a_[31mb",
            "trailing___"
        ]
    );
    assert_eq!(
        std::fs::read_dir(&base).unwrap().count(),
        1,
        "nothing beside downloads"
    );

    // Conflicts: asked per file, an answer can apply to the rest.
    let d = base.join("d");
    std::fs::create_dir(&d).unwrap();
    for n in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(d.join(n), format!("new {n}")).unwrap();
    }
    let first = req(Direction::Upload, remote, d.clone());
    until(&q, first, "done", |s| *s == State::Done);
    in_vsftpd("echo -n mine > /home/dave/q/d/a.txt");
    let again = req(Direction::Upload, remote, d.clone());
    let st = until(&q, again, "asking", |s| matches!(s, State::Conflict { .. }));
    assert!(
        matches!(&st, State::Conflict { file } if file.ends_with("d/a.txt")),
        "{st:?}"
    );
    q.answer(again, Resolve::KeepBoth, false);
    until(
        &q,
        again,
        "asking again",
        |s| matches!(s, State::Conflict { file } if file.ends_with("b.txt")),
    );
    q.answer(again, Resolve::Skip, true);
    until(&q, again, "done", |s| *s == State::Done);
    let read = |p: &[u8]| {
        let f = block(s.open_read(p)).unwrap();
        let b = block(s.read(&f, 0, 64)).unwrap();
        block(s.close(f)).unwrap();
        b
    };
    assert_eq!(read(b"/home/dave/q/d/a.txt"), b"mine");
    assert_eq!(read(b"/home/dave/q/d/a (1).txt"), b"new a.txt");
    assert_eq!(names(b"/home/dave/q/d").len(), 4);

    // Cancel mid-way, each direction: no part and no file left behind.
    let big = base.join("big.bin");
    std::fs::write(&big, vec![7u8; 64 << 20]).unwrap();
    let up = req(Direction::Upload, remote, big.clone());
    until(&q, up, "running", |_| {
        q.get(up)
            .unwrap()
            .items
            .first()
            .is_some_and(|i| i.done >= 1 << 20)
    });
    q.cancel(up);
    assert_eq!(q.get(up).unwrap().state, State::Cancelled);
    let gone = |what: &str, ok: &dyn Fn() -> bool| {
        let end = Instant::now() + Duration::from_secs(10);
        while !ok() {
            assert!(Instant::now() < end, "{what} is still there");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    gone("the remote part", &|| {
        !names(remote).iter().any(|n| n.starts_with(b"big.bin"))
    });

    in_vsftpd(
        "head -c 67108864 /dev/zero > /home/dave/q/down.bin && chown dave /home/dave/q/down.bin",
    );
    let down = req(Direction::Download, b"/home/dave/q/down.bin", base.clone());
    until(&q, down, "running", |_| {
        q.get(down)
            .unwrap()
            .items
            .first()
            .is_some_and(|i| i.done >= 1 << 20)
    });
    q.cancel(down);
    gone("the local part", &|| {
        !base.join("down.bin").exists() && !base.join(format!("down.bin{PART}")).exists()
    });

    assert!(block(terminax_core::sftp::remove_tree(&*s, remote)).is_empty());
    std::fs::remove_dir_all(&base).unwrap();
}

/// FTP through a SOCKS5 proxy, control and data connections both, in the clear and over TLS,
/// without and with a proxy login (ADR 0013).
#[test]
fn through_a_socks5_proxy() {
    if !enabled() {
        return;
    }
    for (port, security) in [(PLAIN, Security::None), (EXPLICIT, Security::Explicit)] {
        for login in [None, Some("proxy-pw")] {
            let via = terminax_core::net::Via::Socks5 {
                host: "127.0.0.1".into(),
                port: if login.is_some() { 1081 } else { 1080 },
                login: login.map(|pw| ("proxyuser".into(), Zeroizing::new(pw.into()))),
            };
            let mut t = target(port, security, Some("dave"), None);
            t.via = via.clone();
            let s = match block(ftp::connect(t)) {
                Ok(s) => s,
                Err(Failure::UnknownHost { key, .. }) => {
                    let mut t = target(port, security, Some("dave"), Some(key));
                    t.via = via;
                    block(ftp::connect(t)).unwrap()
                }
                Err(e) => panic!("{e}"),
            };
            // A listing needs a data connection, which goes through the proxy too.
            let v = list(&s, b"/home/dave").unwrap();
            assert!(!v.is_empty(), "{port} {login:?}: empty listing");
        }
    }
}
