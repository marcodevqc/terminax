use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI64};
use std::sync::mpsc;

use super::*;
use crate::sftp::tests::sftp;
use crate::sftp::{Entry, SftpFile, SftpSession};
use crate::ssh::fixture::Fixture;

/// The fixture's SFTP Session, whose "connection" drops after `budget` bytes of file data.
struct Flaky {
    s: Arc<SftpSession>,
    budget: AtomicI64,
    broken: AtomicBool,
    /// Refuses to write after the start of an existing file, as FTP servers that refuse APPE.
    no_append: AtomicBool,
}

impl Flaky {
    fn new(s: &Arc<SftpSession>, budget: i64) -> Arc<Self> {
        Arc::new(Flaky {
            s: s.clone(),
            budget: AtomicI64::new(budget),
            broken: AtomicBool::new(false),
            no_append: AtomicBool::new(false),
        })
    }

    fn up(&self) -> FsResult<()> {
        if self.broken.load(Ordering::SeqCst) {
            return Err(FsError::new(b"", Reason::ConnectionLost));
        }
        Ok(())
    }

    fn spend(&self, n: usize) -> FsResult<()> {
        if self.budget.fetch_sub(n as i64, Ordering::SeqCst) < n as i64 {
            self.broken.store(true, Ordering::SeqCst);
        }
        self.up()
    }
}

impl FileSession for Flaky {
    type File = SftpFile;

    async fn list(&self, dir: &[u8], batch: &mut (dyn FnMut(Vec<Entry>) + Send)) -> FsResult<()> {
        self.up()?;
        self.s.list(dir, batch).await
    }
    async fn stat(&self, path: &[u8], follow: bool) -> FsResult<Entry> {
        self.up()?;
        self.s.stat(path, follow).await
    }
    async fn realpath(&self, path: &[u8]) -> FsResult<Vec<u8>> {
        self.up()?;
        self.s.realpath(path).await
    }
    async fn open_read(&self, path: &[u8]) -> FsResult<SftpFile> {
        self.up()?;
        self.s.open_read(path).await
    }
    async fn open_write(&self, path: &[u8], fresh: bool) -> FsResult<SftpFile> {
        self.up()?;
        if !fresh && self.no_append.load(Ordering::SeqCst) {
            return Err(FsError::new(path, Reason::NoAppend));
        }
        self.s.open_write(path, fresh).await
    }
    async fn read(&self, f: &SftpFile, offset: u64, len: u32) -> FsResult<Vec<u8>> {
        self.up()?;
        let d = self.s.read(f, offset, len).await?;
        self.spend(d.len())?;
        Ok(d)
    }
    async fn write(&self, f: &SftpFile, offset: u64, data: Vec<u8>) -> FsResult<()> {
        self.spend(data.len())?;
        self.s.write(f, offset, data).await
    }
    async fn close(&self, f: SftpFile) -> FsResult<()> {
        self.up()?;
        self.s.close(f).await
    }
    async fn rename(&self, from: &[u8], to: &[u8], overwrite: bool) -> FsResult<()> {
        self.up()?;
        self.s.rename(from, to, overwrite).await
    }
    async fn remove_file(&self, path: &[u8]) -> FsResult<()> {
        self.up()?;
        self.s.remove_file(path).await
    }
    async fn remove_dir(&self, path: &[u8]) -> FsResult<()> {
        self.up()?;
        self.s.remove_dir(path).await
    }
    async fn mkdir(&self, path: &[u8]) -> FsResult<()> {
        self.up()?;
        self.s.mkdir(path).await
    }
    async fn chmod(&self, path: &[u8], mode: u32) -> FsResult<()> {
        self.up()?;
        self.s.chmod(path, mode).await
    }
    async fn set_modified(&self, path: &[u8], mtime: u32) -> FsResult<()> {
        self.up()?;
        self.s.set_modified(path, mtime).await
    }
    fn chunk(&self) -> u32 {
        self.s.chunk()
    }
}

const NEVER: i64 = i64::MAX;

struct Rig {
    f: Fixture,
    _c: crate::ssh::Connected,
    s: Arc<SftpSession>,
    q: Queue<Flaky>,
    events: mpsc::Receiver<Event>,
    local: PathBuf,
}

fn rig(seed: u8) -> Rig {
    let (f, c, s) = sftp(seed);
    let (tx, events) = mpsc::channel();
    let q = Queue::new(move |e| drop(tx.send(e)));
    let local = f.root.as_ref().unwrap().with_extension("local");
    let _ = fs::remove_dir_all(&local);
    fs::create_dir_all(&local).unwrap();
    Rig {
        f,
        _c: c,
        s: Arc::new(s),
        q,
        events,
        local,
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.local);
    }
}

impl Rig {
    fn remote(&self) -> &Path {
        self.f.root.as_deref().unwrap()
    }

    fn connect(&self, budget: i64) -> Arc<Flaky> {
        let f = Flaky::new(&self.s, budget);
        self.q.attach("pane", f.clone(), "alice@fixture:22");
        f
    }

    fn add(&self, direction: Direction, remote: &[u8], local: &Path) -> u64 {
        self.q.add(Request {
            group: "pane".into(),
            session: "alice@fixture".into(),
            profile: None,
            direction,
            remote: remote.to_vec(),
            local: local.to_owned(),
        })
    }

    fn wait(&self, id: u64, what: &str, ok: impl Fn(&State) -> bool) -> Transfer {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            let t = self.q.get(id).unwrap();
            if ok(&t.state) {
                return t;
            }
            assert!(Instant::now() < end, "never {what}: {:?}", t.state);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn done(&self, id: u64) -> Transfer {
        self.wait(id, "done", |s| {
            assert!(!matches!(s, State::Failed { .. }), "{s:?}");
            *s == State::Done
        })
    }
}

/// Bytes that differ at every offset, so a misplaced chunk shows.
fn data(n: usize, seed: u32) -> Vec<u8> {
    let mut x = seed.wrapping_mul(2_654_435_761) | 1;
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as u8
        })
        .collect()
}

fn mtime(p: &Path) -> u32 {
    secs(fs::metadata(p).unwrap().modified())
}

fn set_mtime(p: &Path, t: u32) {
    fs::File::options()
        .write(true)
        .open(p)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(t.into()))
        .unwrap();
}

/// Every file under `dir`, relative, sorted.
fn tree(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_owned()];
    while let Some(d) = todo.pop() {
        for e in fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                todo.push(p.clone());
            }
            out.push(p.strip_prefix(dir).unwrap().to_owned());
        }
    }
    out.sort();
    out
}

fn no_parts(dir: &Path) {
    let parts: Vec<_> = tree(dir)
        .into_iter()
        .filter(|p| p.to_string_lossy().ends_with(PART))
        .collect();
    assert!(parts.is_empty(), "left behind: {parts:?}");
}

#[test]
fn files_and_folders_go_both_ways_with_their_times() {
    let r = rig(60);
    r.connect(NEVER);
    let src = r.remote().join("src");
    fs::create_dir_all(src.join("sub/deeper")).unwrap();
    fs::write(src.join("a.bin"), data(300_000, 1)).unwrap();
    fs::write(src.join("sub/b.txt"), b"bee").unwrap();
    fs::write(src.join("sub/deeper/empty"), b"").unwrap();
    set_mtime(&src.join("a.bin"), 1_500_000_000);

    let down = r.add(Direction::Download, b"/src", &r.local);
    let t = r.done(down);
    assert_eq!(t.items.iter().filter(|i| !i.dir).count(), 3);
    let got = r.local.join("src");
    assert_eq!(tree(&got), tree(&src));
    assert_eq!(fs::read(got.join("a.bin")).unwrap(), data(300_000, 1));
    assert_eq!(mtime(&got.join("a.bin")), 1_500_000_000);
    no_parts(&r.local);

    // And back up, into another remote folder.
    fs::create_dir(r.remote().join("back")).unwrap();
    let up = r.add(Direction::Upload, b"/back", &got);
    r.done(up);
    let back = r.remote().join("back/src");
    assert_eq!(tree(&back), tree(&src));
    assert_eq!(fs::read(back.join("a.bin")).unwrap(), data(300_000, 1));
    assert_eq!(mtime(&back.join("a.bin")), 1_500_000_000);
    no_parts(r.remote());

    let v = r.q.list().into_iter().find(|v| v.id == down).unwrap();
    assert_eq!((v.done, v.total, v.files), (300_003, 300_003, 3));
}

#[test]
fn a_dropped_connection_resumes_byte_identical_at_any_offset() {
    let size = 2_000_000;
    for (i, cut) in [0i64, 1, 100_000, 1_000_000, size as i64 - 1]
        .into_iter()
        .enumerate()
    {
        let r = rig(61 + i as u8);
        fs::write(r.remote().join("f.bin"), data(size, 7)).unwrap();

        r.connect(cut);
        let down = r.add(Direction::Download, b"/f.bin", &r.local);
        r.wait(down, "waiting", |s| *s == State::Waiting);
        r.connect(NEVER); // the Pane reconnected
        r.done(down);
        assert_eq!(
            fs::read(r.local.join("f.bin")).unwrap(),
            data(size, 7),
            "cut at {cut}"
        );
        no_parts(&r.local);

        fs::create_dir(r.remote().join("up")).unwrap();
        r.connect(cut);
        let up = r.add(Direction::Upload, b"/up", &r.local.join("f.bin"));
        r.wait(up, "waiting", |s| *s == State::Waiting);
        r.connect(NEVER);
        r.done(up);
        assert_eq!(
            fs::read(r.remote().join("up/f.bin")).unwrap(),
            data(size, 7),
            "cut at {cut}"
        );
        no_parts(r.remote());
    }
}

#[test]
fn an_upload_the_server_cannot_resume_starts_over_and_says_why() {
    let r = rig(72);
    fs::create_dir(r.remote().join("up")).unwrap();
    let src = r.local.join("f.bin");
    fs::write(&src, data(1_000_000, 3)).unwrap();
    r.connect(400_000);
    let id = r.add(Direction::Upload, b"/up", &src);
    r.wait(id, "waiting", |s| *s == State::Waiting);
    assert!(
        r.q.get(id).unwrap().items[0].done > 0,
        "some bytes landed first"
    );

    r.connect(NEVER).no_append.store(true, Ordering::SeqCst);
    let t = r.done(id);
    assert_eq!(
        fs::read(r.remote().join("up/f.bin")).unwrap(),
        data(1_000_000, 3)
    );
    assert_eq!(t.items[0].done, 1_000_000, "counted once, not twice");
    assert_eq!(
        t.note.as_deref(),
        Some("This server cannot resume uploads, so f.bin started over")
    );
    no_parts(r.remote());
}

#[test]
fn a_changed_source_starts_over_and_says_why() {
    let r = rig(70);
    let f = r.remote().join("f.bin");
    fs::write(&f, data(1_000_000, 1)).unwrap();
    set_mtime(&f, 1_400_000_000);
    r.connect(500_000);
    let id = r.add(Direction::Download, b"/f.bin", &r.local);
    r.wait(id, "waiting", |s| *s == State::Waiting);
    assert!(
        r.q.get(id).unwrap().items[0].done > 0,
        "some bytes landed first"
    );

    fs::write(&f, data(900_000, 2)).unwrap();
    r.connect(NEVER);
    let t = r.done(id);
    assert_eq!(fs::read(r.local.join("f.bin")).unwrap(), data(900_000, 2));
    assert_eq!(
        t.note.as_deref(),
        Some("f.bin changed since the transfer started, so it started over")
    );
}

#[test]
fn cancel_leaves_nothing_behind() {
    let r = rig(71);
    fs::write(r.remote().join("f.bin"), data(1_000_000, 3)).unwrap();
    r.connect(400_000);
    let id = r.add(Direction::Download, b"/f.bin", &r.local);
    r.wait(id, "waiting", |s| *s == State::Waiting);
    assert!(r.local.join(format!("f.bin{PART}")).exists());
    r.q.cancel(id);
    assert_eq!(r.q.get(id).unwrap().state, State::Cancelled);
    assert!(tree(&r.local).is_empty(), "{:?}", tree(&r.local));

    // An upload cancelled while its Session is down: its part goes when the Session is back.
    fs::create_dir(r.remote().join("up")).unwrap();
    fs::write(r.local.join("u.bin"), data(1_000_000, 4)).unwrap();
    r.connect(400_000);
    let up = r.add(Direction::Upload, b"/up", &r.local.join("u.bin"));
    r.wait(up, "waiting", |s| *s == State::Waiting);
    assert!(r.remote().join(format!("up/u.bin{PART}")).exists());
    r.q.cancel(up);
    r.connect(NEVER);
    let end = Instant::now() + Duration::from_secs(5);
    while !tree(&r.remote().join("up")).is_empty() {
        assert!(Instant::now() < end, "{:?}", tree(&r.remote().join("up")));
        std::thread::sleep(Duration::from_millis(10));
    }

    // A running one, cancelled mid-way.
    let big = r.remote().join("big.bin");
    fs::write(&big, data(8_000_000, 5)).unwrap();
    let id = r.add(Direction::Download, b"/big.bin", &r.local);
    r.wait(id, "running", |s| *s == State::Running);
    r.q.cancel(id);
    std::thread::sleep(Duration::from_millis(300));
    assert!(r.q.get(id).unwrap().state == State::Cancelled);
    assert!(!r.local.join("big.bin").exists());
    assert!(!r.local.join(format!("big.bin{PART}")).exists());
}

#[test]
fn hostile_remote_names_cannot_escape_the_download_folder() {
    let r = rig(72);
    r.connect(NEVER);
    fs::create_dir(r.remote().join("hostile")).unwrap();
    fs::write(r.remote().join("hostile/payload"), b"gotcha").unwrap();
    let into = r.local.join("downloads");
    fs::create_dir(&into).unwrap();
    let id = r.add(Direction::Download, b"/hostile", &into);
    r.done(id);
    let names: Vec<String> = tree(&into.join("hostile"))
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        names,
        // `..` itself never comes out of a listing.
        [
            ".._escape.txt",
            "C_evil.txt",
            "_CON",
            "_abs.txt",
            "_nul.txt",
            "a_b.txt",
            "payload",
            "trailing__"
        ]
    );
    // Nothing outside the chosen folder.
    assert_eq!(
        tree(&r.local),
        [PathBuf::from("downloads")]
            .into_iter()
            .chain(
                tree(&into)
                    .into_iter()
                    .map(|p| Path::new("downloads").join(p))
            )
            .collect::<Vec<_>>()
    );
}

#[test]
fn conflicts_are_asked_and_answers_can_apply_to_all() {
    let r = rig(73);
    r.connect(NEVER);
    let src = r.remote().join("d");
    fs::create_dir(&src).unwrap();
    for n in ["a.txt", "b.txt", "c.txt"] {
        fs::write(src.join(n), format!("new {n}")).unwrap();
    }
    let first = r.add(Direction::Download, b"/d", &r.local);
    r.done(first);
    fs::write(r.local.join("d/a.txt"), b"mine").unwrap();

    let again = r.add(Direction::Download, b"/d", &r.local);
    let t = r.wait(again, "asking", |s| matches!(s, State::Conflict { .. }));
    let State::Conflict { file } = t.state else {
        unreachable!()
    };
    assert!(file.ends_with("d/a.txt"), "{file}");
    r.q.answer(again, Resolve::KeepBoth, false);
    r.wait(
        again,
        "asking again",
        |s| matches!(s, State::Conflict { file } if file.ends_with("b.txt")),
    );
    r.q.answer(again, Resolve::Skip, true);
    r.done(again);
    assert_eq!(fs::read(r.local.join("d/a.txt")).unwrap(), b"mine");
    assert_eq!(fs::read(r.local.join("d/a (1).txt")).unwrap(), b"new a.txt");
    assert_eq!(fs::read(r.local.join("d/c.txt")).unwrap(), b"new c.txt");
    assert!(!r.local.join("d/b (1).txt").exists());

    let third = r.add(Direction::Download, b"/d/c.txt", &r.local.join("d"));
    r.wait(third, "asking", |s| matches!(s, State::Conflict { .. }));
    fs::write(src.join("c.txt"), b"newer").unwrap();
    r.q.answer(third, Resolve::Overwrite, false);
    r.done(third);
    assert_eq!(fs::read(r.local.join("d/c.txt")).unwrap(), b"newer");
}

#[test]
fn at_most_the_limit_run_at_once_per_session_the_rest_in_order() {
    let r = rig(74);
    for i in 0..6 {
        fs::write(r.remote().join(format!("f{i}")), data(400_000, i)).unwrap();
    }
    r.connect(NEVER);
    let ids: Vec<u64> = (0..6)
        .map(|i| r.add(Direction::Download, format!("/f{i}").as_bytes(), &r.local))
        .collect();
    for &id in &ids {
        r.done(id);
    }
    let mut running = HashSet::new();
    let mut most = 0;
    let mut started = Vec::new();
    for e in r.events.try_iter() {
        if let Event::Changed(v) = e {
            if v.state == State::Running {
                if running.insert(v.id) {
                    started.push(v.id);
                }
            } else {
                running.remove(&v.id);
            }
            most = most.max(running.len());
        }
    }
    assert!(most <= DEFAULT_LIMIT, "{most} at once");
    assert_eq!(started, ids, "started in the order they were queued");
}

#[test]
fn pause_and_resume() {
    let r = rig(75);
    fs::write(r.remote().join("f.bin"), data(1_000_000, 9)).unwrap();
    r.connect(300_000);
    let id = r.add(Direction::Download, b"/f.bin", &r.local);
    r.wait(id, "waiting", |s| *s == State::Waiting);
    r.q.pause(id);
    r.connect(NEVER);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        r.q.get(id).unwrap().state,
        State::Paused,
        "a paused one stays paused"
    );
    r.q.resume(id);
    r.done(id);
    assert_eq!(fs::read(r.local.join("f.bin")).unwrap(), data(1_000_000, 9));
}

#[test]
fn progress_events_are_at_most_ten_a_second() {
    let r = rig(76);
    fs::write(r.remote().join("f.bin"), data(8_000_000, 11)).unwrap();
    r.connect(NEVER);
    let start = Instant::now();
    let id = r.add(Direction::Download, b"/f.bin", &r.local);
    r.done(id);
    let took = start.elapsed();
    let running = r
        .events
        .try_iter()
        .filter(|e| matches!(e, Event::Changed(v) if v.id == id && v.state == State::Running))
        .count();
    // Ticks, plus the few state changes (started, scanned, resumed at, finished).
    let allowed = (took.as_millis() / 100) as usize + 6;
    assert!(running <= allowed, "{running} events in {took:?}");
}

#[test]
fn local_names_are_one_safe_component() {
    let n = |s: &[u8]| local_name(s).into_string().unwrap();
    assert_eq!(n(b"report.pdf"), "report.pdf");
    assert_eq!(n(b".."), "__");
    assert_eq!(n(b"."), "_");
    assert_eq!(n(b""), "_");
    assert_eq!(n(b"../../etc/passwd"), ".._.._etc_passwd");
    assert_eq!(n(b"C:\\Windows"), "C__Windows");
    assert_eq!(n(b"con.txt"), "_con.txt");
    assert_eq!(n(b"LPT9"), "_LPT9");
    assert_eq!(n(b"COM10"), "COM10");
    assert_eq!(n(b"a\x1b[31mb"), "a_[31mb");
    assert_eq!(n(b"dots. ."), "dots___");
    assert_eq!(numbered(b"a.tar.gz", 2), b"a.tar (2).gz");
    assert_eq!(numbered(b".bashrc", 1), b".bashrc (1)");
}

#[test]
fn a_moved_profile_takes_its_transfers_with_it() {
    let r = rig(73);
    fs::write(r.remote().join("f.bin"), data(1_000_000, 6)).unwrap();
    fs::write(r.remote().join("big.bin"), data(8_000_000, 7)).unwrap();
    let add = |name: &[u8]| {
        r.q.add(Request {
            group: "pane".into(),
            session: "alice@fixture".into(),
            profile: Some("p".into()),
            direction: Direction::Download,
            remote: name.to_vec(),
            local: r.local.clone(),
        })
    };
    // Waiting for its Session: gone at once, and the next Session never sees it.
    r.connect(400_000);
    let idle = add(b"/f.bin");
    r.wait(idle, "waiting", |s| *s == State::Waiting);
    r.q.cancel_profile("p");
    assert!(r.q.get(idle).is_none());

    // Running: stops, cleans up, then goes; it cannot be resumed meanwhile.
    r.connect(NEVER);
    let busy = add(b"/big.bin");
    r.wait(busy, "running", |s| *s == State::Running);
    r.q.cancel_profile("p");
    r.q.resume(busy);
    let end = Instant::now() + Duration::from_secs(5);
    while r.q.get(busy).is_some() {
        assert_ne!(r.q.get(busy).unwrap().state, State::Running);
        assert!(Instant::now() < end, "never removed");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(tree(&r.local).is_empty(), "{:?}", tree(&r.local));
}

#[test]
fn a_transfer_runs_only_on_the_server_it_was_made_on() {
    let r = rig(74);
    fs::create_dir(r.remote().join("up")).unwrap();
    fs::write(r.local.join("u.bin"), data(1_000_000, 8)).unwrap();
    r.connect(400_000);
    let up = r.add(Direction::Upload, b"/up", &r.local.join("u.bin"));
    r.wait(up, "waiting", |s| *s == State::Waiting);
    let part = r.remote().join(format!("up/u.bin{PART}"));
    assert!(part.exists());

    // The Pane now reaches another server: nothing wakes, nothing is sent or removed there.
    r.q.attach("pane", Flaky::new(&r.s, NEVER), "eve@elsewhere:22");
    r.q.resume(up);
    r.q.cancel(up);
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        part.exists(),
        "a part file is only removed on its own server"
    );
    assert!(!r.remote().join("up/u.bin").exists());

    // A Transfer added there is bound to that server, not this one.
    let there = r.add(Direction::Upload, b"/up", &r.local.join("u.bin"));
    assert_eq!(r.q.get(there).unwrap().dest, "eve@elsewhere:22");
    r.q.cancel(there);

    // Back on its own server: the part goes.
    r.connect(NEVER);
    let end = Instant::now() + Duration::from_secs(5);
    while part.exists() {
        assert!(Instant::now() < end, "part file never removed");
        std::thread::sleep(Duration::from_millis(10));
    }
}
