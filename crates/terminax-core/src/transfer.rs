//! The Transfer Queue's engine: uploads and downloads of files and whole folders across all
//! Sessions, a few at once per Session, resumable (ADR 0008).
//!
//! Bytes go to `<name>.terminax-part` and are renamed into place once complete and the right
//! size, so a broken transfer never leaves a truncated file under the real name. A Transfer
//! that stops (paused, failed, connection lost) continues from what reached the part file,
//! after checking the source's size and modification time have not changed.

use std::collections::{HashMap, VecDeque};
use std::ffi::{OsStr, OsString};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

use futures::stream::{self, StreamExt};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::sync::oneshot;

use crate::sftp::{self, FileSession, FsError, FsResult, Kind, Reason};

/// Appended to a file's name while it is being written.
pub const PART: &str = ".terminax-part";
/// Requests in flight per file (ADR 0008): with 256 KiB chunks, 16 MiB at most.
const IN_FLIGHT: usize = 64;
/// At most 10 progress events a second per Transfer.
const TICK: Duration = Duration::from_millis(100);
/// Transfers running at once per Session unless set otherwise.
pub const DEFAULT_LIMIT: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Upload,
    Download,
}

/// What to do when the destination already has a file of that name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Resolve {
    Overwrite,
    Skip,
    KeepBoth,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum State {
    Queued,
    Running,
    Paused,
    /// The connection dropped; it continues when its Session is back.
    Waiting,
    /// `file` is already at the destination: see [`Queue::answer`].
    Conflict {
        file: String,
    },
    Done,
    Failed {
        reason: String,
    },
    Cancelled,
}

/// One file or folder of a Transfer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    #[serde(with = "ui_path")]
    pub remote: Vec<u8>,
    pub local: PathBuf,
    pub dir: bool,
    /// The source's size and modification time when it was first read: a resume checks them.
    pub size: u64,
    pub mtime: u32,
    /// Bytes in the part file, counted from the start.
    pub done: u64,
    pub finished: bool,
    /// The user (or the Transfer's policy) chose to replace what is at the destination.
    #[serde(default)]
    pub overwrite: bool,
}

/// Everything about one Transfer; also what is kept (in the Vault) to resume it later.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Transfer {
    pub id: u64,
    /// Whose File Session carries it: the Pane.
    pub group: String,
    /// The Session as the user knows it, e.g. `alice@web-1`.
    pub session: String,
    /// The Profile it was made from, so it can be resumed after a restart.
    pub profile: Option<String>,
    /// The server it was made on (`user@host:port`, from the Session, never the UI). It runs
    /// only on a File Session to the same server; empty never runs.
    #[serde(default)]
    pub dest: String,
    pub direction: Direction,
    /// Download: the remote file or folder. Upload: the remote folder it goes into.
    #[serde(with = "ui_path")]
    pub remote: Vec<u8>,
    /// Upload: the local file or folder. Download: the local folder it goes into.
    pub local: PathBuf,
    pub state: State,
    /// Empty until the source has been read (a folder walked).
    pub items: Vec<Item>,
    pub scanned: bool,
    /// The answer to a conflict, given "for the rest of this Transfer".
    pub policy: Option<Resolve>,
    /// Something the user should know, e.g. that a changed source started over.
    pub note: Option<String>,
}

/// What the UI shows of a Transfer: no per-file list (see [`Queue::items`]).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub id: u64,
    pub group: String,
    pub session: String,
    pub direction: Direction,
    pub name: String,
    pub state: State,
    pub files: usize,
    pub done: u64,
    pub total: u64,
    /// Bytes a second over the last few seconds.
    pub rate: u64,
    /// Seconds left at that rate.
    pub eta: Option<u64>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "event", rename_all = "kebab-case")]
pub enum Event {
    Changed(View),
    Removed { ids: Vec<u64> },
}

pub struct Request {
    pub group: String,
    pub session: String,
    pub profile: Option<String>,
    pub direction: Direction,
    pub remote: Vec<u8>,
    pub local: PathBuf,
}

mod ui_path {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(p: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&crate::sftp::path_to_ui(p))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        Ok(crate::sftp::path_from_ui(&String::deserialize(d)?))
    }
}

impl Transfer {
    /// The file or folder the user chose, by name.
    pub fn top_name(&self) -> String {
        match self.direction {
            Direction::Download => sftp::display(sftp::basename(&self.remote)),
            Direction::Upload => self.local.file_name().map_or_else(
                || self.local.display().to_string(),
                |n| n.to_string_lossy().into(),
            ),
        }
    }

    /// (bytes done, bytes in all) over its files.
    pub fn totals(&self) -> (u64, u64) {
        self.items
            .iter()
            .filter(|i| !i.dir)
            .fold((0, 0), |(d, t), i| (d + i.done, t + i.size))
    }

    /// The file being worked on, if any.
    fn current(&self) -> Option<&Item> {
        self.items.iter().find(|i| !i.finished && !i.dir)
    }
}

// ---- local names ----

#[cfg(unix)]
fn os_bytes(s: &OsStr) -> Vec<u8> {
    std::os::unix::ffi::OsStrExt::as_bytes(s).to_vec()
}
#[cfg(not(unix))]
fn os_bytes(s: &OsStr) -> Vec<u8> {
    s.to_string_lossy().into_owned().into_bytes()
}
#[cfg(unix)]
fn os_from(b: Vec<u8>) -> OsString {
    std::os::unix::ffi::OsStringExt::from_vec(b)
}
#[cfg(not(unix))]
fn os_from(b: Vec<u8>) -> OsString {
    String::from_utf8_lossy(&b).into_owned().into()
}

const RESERVED: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// A remote file name made safe as one local path component on every platform: no `/`, `\`,
/// drive letters (`:`), `..`, control characters or reserved Windows device names. Unsafe
/// characters become `_`; a reserved name gets a leading `_`. The same rules apply on every
/// platform so a folder downloads to the same names everywhere.
pub fn local_name(remote: &[u8]) -> OsString {
    let mut b: Vec<u8> = remote
        .iter()
        .map(|&c| {
            if c < 0x20 || c == 0x7f || b"<>:\"/\\|?*".contains(&c) {
                b'_'
            } else {
                c
            }
        })
        .collect();
    // Windows drops trailing dots and spaces (so `a.` would land on `a`); this also covers `..`.
    let keep = b
        .iter()
        .rposition(|c| *c != b'.' && *c != b' ')
        .map_or(0, |i| i + 1);
    b[keep..].fill(b'_');
    if b.is_empty() {
        b.push(b'_');
    }
    let stem = b.split(|c| *c == b'.').next().unwrap_or(&[]);
    let stem = String::from_utf8_lossy(stem)
        .trim_end()
        .to_ascii_uppercase();
    if RESERVED.contains(&stem.as_str()) {
        b.insert(0, b'_');
    }
    os_from(b)
}

/// `name (n).ext`
fn numbered(name: &[u8], n: u32) -> Vec<u8> {
    let dot = name.iter().rposition(|c| *c == b'.').filter(|&i| i > 0);
    let (stem, ext) = name.split_at(dot.unwrap_or(name.len()));
    [stem, format!(" ({n})").as_bytes(), ext].concat()
}

fn with_part(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(PART);
    PathBuf::from(s)
}

fn remote_part(p: &[u8]) -> Vec<u8> {
    [p, PART.as_bytes()].concat()
}

fn local_err(path: &Path, e: std::io::Error) -> FsError {
    use std::io::ErrorKind as K;
    let reason = match e.kind() {
        K::NotFound => Reason::NotFound,
        K::PermissionDenied => Reason::PermissionDenied,
        K::AlreadyExists => Reason::Exists,
        _ => Reason::Other(e.to_string()),
    };
    FsError::new(path.to_string_lossy().as_bytes(), reason)
}

fn secs(t: std::io::Result<std::time::SystemTime>) -> u32 {
    t.ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs().min(u64::from(u32::MAX)) as u32)
}

// ---- the queue ----

const RUN: u8 = 0;
const STOP: u8 = 1;

struct Slot {
    t: Transfer,
    /// Set while a task runs this Transfer; storing STOP asks it to stop.
    ctl: Option<Arc<AtomicU8>>,
    ask: Option<oneshot::Sender<Resolve>>,
    last_emit: Option<Instant>,
    /// (when, bytes done), for the rate.
    samples: VecDeque<(Instant, u64)>,
    /// Its Profile moved or went: removed once its task stops, never run again.
    revoked: bool,
}

struct Shared<F> {
    slots: Vec<Slot>,
    /// By group: the attached File Session and the server it reaches.
    sessions: HashMap<String, (Arc<F>, String)>,
    /// Remote part files of Transfers cancelled while their Session was down, by group, with
    /// the server they are on.
    orphans: HashMap<String, Vec<(String, Vec<u8>)>>,
    limit: usize,
    next: u64,
}

struct Inner<F> {
    shared: Mutex<Shared<F>>,
    on_event: Box<dyn Fn(Event) + Send + Sync>,
}

/// The Transfer Queue. Cheap to clone; every clone is the same queue.
pub struct Queue<F> {
    inner: Arc<Inner<F>>,
}

impl<F> Clone for Queue<F> {
    fn clone(&self) -> Self {
        Queue {
            inner: self.inner.clone(),
        }
    }
}

/// Why a run ended early.
enum Stop {
    /// Paused or cancelled by the user.
    Asked,
    Failed(FsError),
}

impl From<FsError> for Stop {
    fn from(e: FsError) -> Self {
        Stop::Failed(e)
    }
}

type Run<T> = std::result::Result<T, Stop>;

fn view(s: &Slot) -> View {
    let (done, total) = s.t.totals();
    let rate = match (s.samples.front(), s.samples.back()) {
        (Some(a), Some(b)) if b.0 > a.0 => {
            ((b.1.saturating_sub(a.1)) as f64 / (b.0 - a.0).as_secs_f64()) as u64
        }
        _ => 0,
    };
    View {
        id: s.t.id,
        group: s.t.group.clone(),
        session: s.t.session.clone(),
        direction: s.t.direction,
        name: s.t.top_name(),
        state: s.t.state.clone(),
        files: s.t.items.iter().filter(|i| !i.dir).count(),
        done,
        total,
        rate: if s.t.state == State::Running { rate } else { 0 },
        eta: (s.t.state == State::Running && rate > 0)
            .then(|| total.saturating_sub(done) / rate.max(1)),
        note: s.t.note.clone(),
    }
}

impl<F: FileSession> Queue<F> {
    pub fn new(on_event: impl Fn(Event) + Send + Sync + 'static) -> Self {
        Queue {
            inner: Arc::new(Inner {
                shared: Mutex::new(Shared {
                    slots: Vec::new(),
                    sessions: HashMap::new(),
                    orphans: HashMap::new(),
                    limit: DEFAULT_LIMIT,
                    next: 0,
                }),
                on_event: Box::new(on_event),
            }),
        }
    }

    fn with<R>(&self, f: impl FnOnce(&mut Shared<F>) -> R) -> R {
        f(&mut self.inner.shared.lock().unwrap())
    }

    fn emit(&self, e: Event) {
        (self.inner.on_event)(e);
    }

    /// Change one Transfer and tell the UI (always, or at most every [`TICK`] when `tick`).
    fn update(&self, id: u64, tick: bool, f: impl FnOnce(&mut Slot)) {
        let v = self.with(|s| {
            let slot = s.slots.iter_mut().find(|x| x.t.id == id)?;
            f(slot);
            let now = Instant::now();
            if tick && slot.last_emit.is_some_and(|t| now - t < TICK) {
                return None;
            }
            slot.last_emit = Some(now);
            Some(view(slot))
        });
        if let Some(v) = v {
            self.emit(Event::Changed(v));
        }
    }

    pub fn set_limit(&self, n: usize) {
        self.with(|s| s.limit = n.clamp(1, 16));
        self.pump();
    }

    /// Bound to the server of the File Session attached for `r.group`; with none attached it
    /// never runs.
    pub fn add(&self, r: Request) -> u64 {
        self.add_with(r, None)
    }

    /// [`Queue::add`], with the answer to a conflict given up front (an edited file's save
    /// replaces the file it was opened from).
    pub fn add_with(&self, r: Request, policy: Option<Resolve>) -> u64 {
        let (id, dest) = self.with(|s| {
            s.next += 1;
            let dest = s.sessions.get(&r.group).map(|(_, d)| d.clone());
            (s.next, dest.unwrap_or_default())
        });
        self.insert(Transfer {
            id,
            group: r.group,
            session: r.session,
            profile: r.profile,
            dest,
            direction: r.direction,
            remote: r.remote,
            local: r.local,
            state: State::Queued,
            items: Vec::new(),
            scanned: false,
            policy,
            note: None,
        });
        id
    }

    fn insert(&self, t: Transfer) {
        let v = self.with(|s| {
            let slot = Slot {
                t,
                ctl: None,
                ask: None,
                revoked: false,
                last_emit: None,
                samples: VecDeque::new(),
            };
            let v = view(&slot);
            s.slots.push(slot);
            v
        });
        self.emit(Event::Changed(v));
        self.pump();
    }

    /// Transfers kept from an earlier run, now carried by `group`. They wait for its Session.
    pub fn restore(&self, saved: Vec<Transfer>, group: &str) {
        for mut t in saved {
            t.id = self.with(|s| {
                s.next += 1;
                s.next
            });
            t.group = group.to_owned();
            t.state = State::Waiting;
            self.insert(t);
        }
    }

    /// `group`'s File Session is (back) up: its waiting Transfers continue.
    /// `dest` is the server `fs` reaches, as `user@host:port`; only Transfers made on that
    /// server wake.
    pub fn attach(&self, group: &str, fs: Arc<F>, dest: &str) {
        let (woken, parts): (Vec<u64>, Vec<Vec<u8>>) = self.with(|s| {
            s.sessions
                .insert(group.to_owned(), (fs.clone(), dest.to_owned()));
            let woken = s
                .slots
                .iter()
                .filter(|x| {
                    x.t.group == group
                        && x.t.dest == dest
                        && x.t.state == State::Waiting
                        && x.ctl.is_none()
                })
                .map(|x| x.t.id)
                .collect();
            // Part files on another server wait for a Session to that one.
            let (here, other) = s
                .orphans
                .remove(group)
                .unwrap_or_default()
                .into_iter()
                .partition::<Vec<_>, _>(|(d, _)| d == dest);
            if !other.is_empty() {
                s.orphans.insert(group.to_owned(), other);
            }
            (woken, here.into_iter().map(|(_, p)| p).collect())
        });
        if !parts.is_empty() {
            crate::ssh::runtime().spawn(async move {
                for p in parts {
                    let _ = fs.remove_file(&p).await;
                }
            });
        }
        for id in woken {
            self.update(id, false, |s| s.t.state = State::Queued);
        }
        self.pump();
    }

    /// `group`'s Session is gone; its running Transfers will stop and wait for it.
    /// Whether a File Session is attached for `group`, so a new Transfer has a server.
    pub fn attached(&self, group: &str) -> bool {
        self.with(|s| s.sessions.contains_key(group))
    }

    pub fn detach(&self, group: &str) {
        self.with(|s| s.sessions.remove(group));
    }

    /// Let go of `fs` wherever it is attached (its Tab closed), so it can be dropped.
    pub fn detach_fs(&self, fs: &Arc<F>) {
        self.with(|s| s.sessions.retain(|_, (f, _)| !Arc::ptr_eq(f, fs)));
    }

    pub fn get(&self, id: u64) -> Option<Transfer> {
        self.with(|s| s.slots.iter().find(|x| x.t.id == id).map(|x| x.t.clone()))
    }

    pub fn list(&self) -> Vec<View> {
        self.with(|s| s.slots.iter().map(view).collect())
    }

    /// The files of a folder Transfer, as `(path at the destination, bytes done, size, finished)`.
    pub fn items(&self, id: u64) -> Vec<(String, u64, u64, bool)> {
        self.get(id).map_or_else(Vec::new, |t| {
            t.items
                .iter()
                .filter(|i| !i.dir)
                .map(|i| {
                    let name = match t.direction {
                        Direction::Download => i.local.display().to_string(),
                        Direction::Upload => sftp::display(&i.remote),
                    };
                    (name, i.done, i.size, i.finished)
                })
                .collect()
        })
    }

    /// Transfers not done or cancelled, as they would resume.
    pub fn unfinished(&self) -> Vec<Transfer> {
        self.with(|s| {
            s.slots
                .iter()
                .filter(|x| !matches!(x.t.state, State::Done | State::Cancelled))
                .map(|x| x.t.clone())
                .collect()
        })
    }

    /// Ask a running Transfer to stop; returns whether one was running.
    fn stop(s: &mut Slot) -> bool {
        s.ask = None; // a pending conflict question ends unanswered
        match &s.ctl {
            Some(c) => {
                c.store(STOP, Ordering::SeqCst);
                true
            }
            None => false,
        }
    }

    pub fn pause(&self, id: u64) {
        self.update(id, false, |s| {
            if matches!(
                s.t.state,
                State::Queued | State::Running | State::Waiting | State::Conflict { .. }
            ) {
                Self::stop(s);
                s.t.state = State::Paused;
            }
        });
    }

    pub fn pause_all(&self) {
        let ids: Vec<u64> = self.with(|s| s.slots.iter().map(|x| x.t.id).collect());
        ids.into_iter().for_each(|id| self.pause(id));
    }

    /// Paused, failed or cancelled Transfers go back in line.
    pub fn resume(&self, id: u64) {
        self.update(id, false, |s| {
            if !s.revoked
                && matches!(
                    s.t.state,
                    State::Paused | State::Failed { .. } | State::Cancelled
                )
            {
                s.t.state = State::Queued;
                s.t.note = None;
            }
        });
        self.pump();
    }

    pub fn retry(&self, id: u64) {
        self.resume(id);
    }

    /// Stop and remove the part file of the file in progress; finished files stay.
    pub fn cancel(&self, id: u64) {
        let mut idle = None;
        self.update(id, false, |s| {
            if matches!(s.t.state, State::Done | State::Cancelled) {
                return;
            }
            if !Self::stop(s) {
                idle =
                    s.t.current()
                        .cloned()
                        .map(|i| (s.t.direction, s.t.group.clone(), i));
            }
            s.t.state = State::Cancelled;
            s.t.items
                .iter_mut()
                .filter(|i| !i.finished)
                .for_each(|i| i.done = 0);
        });
        // Not running: remove the part file here (a running task removes its own).
        if let Some((dir, group, item)) = idle {
            match dir {
                Direction::Download => {
                    let _ = std::fs::remove_file(with_part(&item.local));
                }
                Direction::Upload => {
                    let part = remote_part(&item.remote);
                    let dest = self.get(id).map(|t| t.dest).unwrap_or_default();
                    let fs = self.with(|s| {
                        s.sessions
                            .get(&group)
                            .filter(|(_, d)| *d == dest)
                            .map(|(fs, _)| fs.clone())
                    });
                    match fs {
                        Some(fs) => drop(crate::ssh::runtime().spawn(async move {
                            let _ = fs.remove_file(&part).await;
                        })),
                        // Removed once the Session is back (see `attach`).
                        None => {
                            self.with(|s| s.orphans.entry(group).or_default().push((dest, part)))
                        }
                    }
                }
            }
        }
    }

    /// Remove every Transfer of a Profile, so none goes on to another server. A running one
    /// stops and cleans up its part file on the Session it already has, then goes. shortcut:
    /// an idle upload's part file stays on the old server; nothing can safely reach it.
    pub fn cancel_profile(&self, profile: &str) {
        let (ids, parts) = self.with(|s| {
            let mine = |x: &Slot| x.t.profile.as_deref() == Some(profile);
            for x in s.slots.iter_mut().filter(|x| mine(x)) {
                x.revoked = true;
                if Self::stop(x) {
                    x.t.state = State::Cancelled;
                }
            }
            let ids: Vec<u64> = s
                .slots
                .iter()
                .filter(|x| mine(x) && x.ctl.is_none())
                .map(|x| x.t.id)
                .collect();
            let parts: Vec<PathBuf> = s
                .slots
                .iter()
                .filter(|x| ids.contains(&x.t.id) && x.t.direction == Direction::Download)
                .filter_map(|x| x.t.current().map(|i| with_part(&i.local)))
                .collect();
            s.slots.retain(|x| !ids.contains(&x.t.id));
            (ids, parts)
        });
        for p in parts {
            let _ = std::fs::remove_file(p);
        }
        if !ids.is_empty() {
            self.emit(Event::Removed { ids });
        }
    }

    /// The user's answer to a conflict; `all` applies it to the rest of this Transfer.
    pub fn answer(&self, id: u64, r: Resolve, all: bool) {
        let tx = self.with(|s| {
            let slot = s.slots.iter_mut().find(|x| x.t.id == id)?;
            if all {
                slot.t.policy = Some(r);
            }
            slot.ask.take()
        });
        if let Some(tx) = tx {
            let _ = tx.send(r);
        }
    }

    /// Forget finished and cancelled Transfers.
    pub fn clear_finished(&self) {
        let ids = self.with(|s| {
            let ids: Vec<u64> = s
                .slots
                .iter()
                .filter(|x| matches!(x.t.state, State::Done | State::Cancelled) && x.ctl.is_none())
                .map(|x| x.t.id)
                .collect();
            s.slots.retain(|x| !ids.contains(&x.t.id));
            ids
        });
        if !ids.is_empty() {
            self.emit(Event::Removed { ids });
        }
    }

    /// Start what may start: queued Transfers, in order, up to the limit per Session.
    fn pump(&self) {
        let (started, changed) = self.with(|s| {
            let mut running: HashMap<String, usize> = HashMap::new();
            for x in s.slots.iter().filter(|x| x.ctl.is_some()) {
                *running.entry(x.t.group.clone()).or_default() += 1;
            }
            let (mut started, mut changed) = (Vec::new(), Vec::new());
            for x in s.slots.iter_mut() {
                if x.t.state != State::Queued || x.ctl.is_some() {
                    continue;
                }
                // Only on a Session to the server it was made on.
                let Some((fs, _)) = s.sessions.get(&x.t.group).filter(|(_, d)| *d == x.t.dest)
                else {
                    x.t.state = State::Waiting;
                    changed.push(view(x));
                    continue;
                };
                let n = running.entry(x.t.group.clone()).or_default();
                if *n >= s.limit {
                    continue;
                }
                *n += 1;
                let ctl = Arc::new(AtomicU8::new(RUN));
                x.ctl = Some(ctl.clone());
                x.t.state = State::Running;
                x.samples.clear();
                changed.push(view(x));
                started.push((x.t.id, fs.clone(), ctl));
            }
            (started, changed)
        });
        for v in changed {
            self.emit(Event::Changed(v));
        }
        for (id, fs, ctl) in started {
            let q = self.clone();
            crate::ssh::runtime().spawn(async move {
                let r = q.work(id, &fs, &ctl).await;
                if matches!(r, Err(Stop::Asked)) && q.cancelled(id) {
                    q.remove_part(id, &fs).await;
                }
                q.finish(id, &fs, r);
            });
        }
    }

    fn cancelled(&self, id: u64) -> bool {
        self.get(id).is_some_and(|t| t.state == State::Cancelled)
    }

    async fn remove_part(&self, id: u64, fs: &F) {
        let Some(t) = self.get(id) else { return };
        let Some(item) = t.current() else { return };
        match t.direction {
            Direction::Download => {
                let _ = tokio::fs::remove_file(with_part(&item.local)).await;
            }
            Direction::Upload => {
                let _ = fs.remove_file(&remote_part(&item.remote)).await;
            }
        }
    }

    fn finish(&self, id: u64, fs: &Arc<F>, r: Run<()>) {
        let lost = matches!(&r, Err(Stop::Failed(e)) if e.reason == Reason::ConnectionLost);
        // After a lost connection: is another Session for this group already attached?
        let back = self.with(|s| {
            let group = s.slots.iter().find(|x| x.t.id == id)?.t.group.clone();
            let same = Arc::ptr_eq(&s.sessions.get(&group)?.0, fs);
            if same && lost {
                s.sessions.remove(&group); // dead; the next attach brings a fresh one
            }
            Some(!same)
        }) == Some(true);
        let mut gone = false;
        self.update(id, false, |s| {
            // Stopped on request: what the user set holds, even if the connection then dropped.
            let asked = s
                .ctl
                .as_ref()
                .is_some_and(|c| c.load(Ordering::SeqCst) == STOP);
            s.ctl = None;
            s.ask = None;
            gone = s.revoked;
            match r {
                Ok(()) => s.t.state = State::Done,
                // The user already set the state (paused, cancelled, or resumed again).
                Err(_) if asked => {}
                Err(Stop::Asked) => {}
                Err(Stop::Failed(_)) if lost => {
                    s.t.state = if back { State::Queued } else { State::Waiting };
                }
                Err(Stop::Failed(e)) => {
                    s.t.state = State::Failed {
                        reason: e.to_string(),
                    }
                }
            }
        });
        if gone {
            self.with(|s| s.slots.retain(|x| x.t.id != id));
            self.emit(Event::Removed { ids: vec![id] });
        }
        self.pump();
    }

    fn check(ctl: &AtomicU8) -> Run<()> {
        if ctl.load(Ordering::SeqCst) == STOP {
            Err(Stop::Asked)
        } else {
            Ok(())
        }
    }

    async fn work(&self, id: u64, fs: &F, ctl: &AtomicU8) -> Run<()> {
        let t = self.get(id).ok_or(Stop::Asked)?;
        if !t.scanned {
            let items = match t.direction {
                Direction::Download => scan_remote(fs, &t.remote, &t.local).await?,
                Direction::Upload => {
                    let (local, remote) = (t.local.clone(), t.remote.clone());
                    tokio::task::spawn_blocking(move || scan_local(&local, &remote))
                        .await
                        .map_err(|e| FsError::new(b"", Reason::Other(e.to_string())))??
                }
            };
            self.update(id, false, |s| {
                s.t.items = items;
                s.t.scanned = true;
            });
        }
        let n = self.get(id).map_or(0, |t| t.items.len());
        for i in 0..n {
            Self::check(ctl)?;
            let (dir, item) = match self.get(id) {
                Some(t) => (t.direction, t.items[i].clone()),
                None => return Err(Stop::Asked),
            };
            if item.finished {
                continue;
            }
            if item.dir {
                match dir {
                    Direction::Download => tokio::fs::create_dir_all(&item.local)
                        .await
                        .map_err(|e| local_err(&item.local, e))?,
                    Direction::Upload => match fs.mkdir(&item.remote).await {
                        Err(e) if e.reason != Reason::Exists => return Err(e.into()),
                        _ => {}
                    },
                }
                self.update(id, false, |s| s.t.items[i].finished = true);
                continue;
            }
            self.file(id, i, dir, item, fs, ctl).await?;
        }
        Ok(())
    }

    /// Wait for the user to say what to do about `file` already being there.
    async fn ask(&self, id: u64, file: String) -> Run<Resolve> {
        let (tx, rx) = oneshot::channel();
        let mut stopped = false;
        self.update(id, false, |s| {
            // A stop that came while we looked keeps its state; dropping `tx` ends the wait.
            stopped = s
                .ctl
                .as_ref()
                .is_none_or(|c| c.load(Ordering::SeqCst) == STOP);
            if !stopped {
                s.t.state = State::Conflict { file };
                s.ask = Some(tx);
            }
        });
        if stopped {
            return Err(Stop::Asked);
        }
        let r = rx.await.map_err(|_| Stop::Asked)?;
        self.update(id, false, |s| s.t.state = State::Running);
        Ok(r)
    }

    async fn file(
        &self,
        id: u64,
        i: usize,
        dir: Direction,
        mut item: Item,
        fs: &F,
        ctl: &AtomicU8,
    ) -> Run<()> {
        // Conflicts are about the real name; a part file of ours is not one.
        let exists = match dir {
            Direction::Download => tokio::fs::symlink_metadata(&item.local).await.is_ok(),
            Direction::Upload => remote_exists(fs, &item.remote).await?,
        };
        let mut overwrite = false;
        // A destination that appeared while a resumable part file waited is asked about too.
        if exists && (item.done == 0 || !item.overwrite) {
            let shown = match dir {
                Direction::Download => item.local.display().to_string(),
                Direction::Upload => sftp::display(&item.remote),
            };
            let policy = self.get(id).and_then(|t| t.policy);
            let r = match policy {
                Some(r) => r,
                None => self.ask(id, shown).await?,
            };
            match r {
                Resolve::Skip => {
                    self.update(id, false, |s| {
                        let it = &mut s.t.items[i];
                        it.finished = true;
                        it.done = it.size;
                    });
                    return Ok(());
                }
                Resolve::Overwrite => {
                    overwrite = true;
                    item.overwrite = true;
                    self.update(id, false, |s| s.t.items[i].overwrite = true);
                }
                Resolve::KeepBoth => {
                    match dir {
                        Direction::Download => item.local = free_local(&item.local).await,
                        Direction::Upload => item.remote = free_remote(fs, &item.remote).await?,
                    }
                    let it = item.clone();
                    self.update(id, false, |s| s.t.items[i] = it);
                }
            }
        } else if exists {
            // Resuming: Replace was chosen before the part file was started.
            overwrite = true;
        }

        // Has the source changed since we started on it?
        let (size, mtime) = match dir {
            Direction::Download => {
                let e = fs.stat(&item.remote, true).await?;
                (e.size, e.modified.unwrap_or(0))
            }
            Direction::Upload => {
                let m = tokio::fs::metadata(&item.local)
                    .await
                    .map_err(|e| local_err(&item.local, e))?;
                (m.len(), secs(m.modified()))
            }
        };
        let mut offset = 0;
        if item.done > 0 {
            if size == item.size && mtime == item.mtime {
                let part = match dir {
                    // Only a plain file of ours is resumed, never what a link points to.
                    Direction::Download => tokio::fs::symlink_metadata(with_part(&item.local))
                        .await
                        .ok()
                        .filter(|m| m.is_file())
                        .map_or(0, |m| m.len()),
                    Direction::Upload => fs
                        .stat(&remote_part(&item.remote), false)
                        .await
                        .ok()
                        .filter(|e| e.kind == Kind::File)
                        .map_or(0, |e| e.size),
                };
                offset = item.done.min(part);
            } else {
                let name = sftp::display(sftp::basename(&item.remote));
                self.update(id, false, |s| {
                    s.t.note = Some(format!(
                        "{name} changed since the transfer started, so it started over"
                    ))
                });
            }
        }
        self.update(id, false, |s| {
            let it = &mut s.t.items[i];
            it.size = size;
            it.mtime = mtime;
            it.done = offset;
        });

        match dir {
            Direction::Download => self.download(id, i, &item, size, offset, fs, ctl).await?,
            Direction::Upload => match self.upload(id, i, &item, size, offset, fs, ctl).await {
                // The server cannot add to the part it holds: send it all again, once.
                Err(Stop::Failed(e)) if offset > 0 && e.reason == Reason::NoAppend => {
                    let name = sftp::display(sftp::basename(&item.remote));
                    self.update(id, false, |s| {
                        s.t.items[i].done = 0;
                        s.samples.clear();
                        s.t.note = Some(format!(
                            "This server cannot resume uploads, so {name} started over"
                        ));
                    });
                    self.upload(id, i, &item, size, 0, fs, ctl).await?
                }
                r => r?,
            },
        }

        // Complete and the right size: into place.
        match dir {
            Direction::Download => {
                let part = with_part(&item.local);
                let len = tokio::fs::metadata(&part)
                    .await
                    .map_err(|e| local_err(&part, e))?
                    .len();
                if len != size {
                    return Err(size_mismatch(&item.remote).into());
                }
                let t = UNIX_EPOCH + Duration::from_secs(mtime.into());
                let p = part.clone();
                tokio::task::spawn_blocking(move || {
                    std::fs::File::options()
                        .write(true)
                        .open(&p)?
                        .set_modified(t)
                })
                .await
                .map_err(|e| FsError::new(b"", Reason::Other(e.to_string())))?
                .map_err(|e| local_err(&part, e))?;
                if !overwrite && tokio::fs::symlink_metadata(&item.local).await.is_ok() {
                    return Err(FsError::new(
                        item.local.to_string_lossy().as_bytes(),
                        Reason::Exists,
                    )
                    .into());
                }
                tokio::fs::rename(&part, &item.local)
                    .await
                    .map_err(|e| local_err(&item.local, e))?;
            }
            Direction::Upload => {
                let part = remote_part(&item.remote);
                if fs.stat(&part, false).await?.size != size {
                    return Err(size_mismatch(&item.remote).into());
                }
                fs.set_modified(&part, mtime).await?;
                fs.rename(&part, &item.remote, overwrite).await?;
            }
        }
        self.update(id, false, |s| {
            let it = &mut s.t.items[i];
            it.finished = true;
            it.done = size;
        });
        Ok(())
    }

    /// `n` more bytes of item `i` reached the part file.
    fn progress(&self, id: u64, i: usize, n: u64) {
        self.update(id, true, |s| {
            s.t.items[i].done += n;
            let done = s.t.totals().0;
            let now = Instant::now();
            if s.samples.back().is_none_or(|(t, _)| now - *t >= TICK) {
                s.samples.push_back((now, done));
            }
            while s
                .samples
                .front()
                .is_some_and(|(t, _)| now - *t > Duration::from_secs(5))
            {
                s.samples.pop_front();
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    async fn download(
        &self,
        id: u64,
        i: usize,
        item: &Item,
        size: u64,
        offset: u64,
        fs: &F,
        ctl: &AtomicU8,
    ) -> Run<()> {
        let part = with_part(&item.local);
        let le = |e| local_err(&part, e);
        let mut open = tokio::fs::OpenOptions::new();
        open.write(true);
        if offset == 0 {
            // A fresh file: whatever had the part's name (even a link) goes first. Its
            // permissions are the system's default, as the finished file's are.
            match tokio::fs::remove_file(&part).await {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(le(e).into()),
                _ => {}
            }
            open.create_new(true);
        }
        let mut out = open.open(&part).await.map_err(le)?;
        out.set_len(offset).await.map_err(le)?;
        out.seek(std::io::SeekFrom::Start(offset))
            .await
            .map_err(le)?;
        let src = fs.open_read(&item.remote).await?;
        let chunk = u64::from(fs.chunk());
        let offsets = (offset..size).step_by(chunk as usize);
        let mut reads = stream::iter(offsets)
            .map(|o| read_full(fs, &src, o, (size - o).min(chunk) as u32))
            .buffered(IN_FLIGHT);
        let mut r = Ok(());
        while let Some(data) = reads.next().await {
            if let Err(e) = Self::check(ctl) {
                r = Err(e);
                break;
            }
            match data {
                Ok(d) => {
                    if let Err(e) = out.write_all(&d).await {
                        r = Err(local_err(&part, e).into());
                        break;
                    }
                    self.progress(id, i, d.len() as u64);
                }
                Err(e) => {
                    r = Err(e.into());
                    break;
                }
            }
        }
        drop(reads);
        let _ = fs.close(src).await;
        out.flush().await.map_err(le)?;
        out.sync_all().await.map_err(le)?;
        r
    }

    #[allow(clippy::too_many_arguments)]
    async fn upload(
        &self,
        id: u64,
        i: usize,
        item: &Item,
        size: u64,
        offset: u64,
        fs: &F,
        ctl: &AtomicU8,
    ) -> Run<()> {
        let le = |e| local_err(&item.local, e);
        let mut src = tokio::fs::File::open(&item.local).await.map_err(le)?;
        src.seek(std::io::SeekFrom::Start(offset))
            .await
            .map_err(le)?;
        let part = remote_part(&item.remote);
        if offset == 0 {
            // Start from a new file, not through whatever had the part's name; the exclusive
            // create below fails if a name reappears in between.
            match fs.remove_file(&part).await {
                Err(e) if e.reason != Reason::NotFound => return Err(e.into()),
                _ => {}
            }
        }
        let dst = fs.open_write(&part, offset == 0).await?;
        let chunk = u64::from(fs.chunk());
        // Read the local file in order; writes go out up to IN_FLIGHT at once and are counted
        // in order, so `done` never claims bytes past a write that did not land.
        let chunks = stream::unfold((src, offset), |(mut f, o)| async move {
            if o >= size {
                return None;
            }
            let mut buf = vec![0; (size - o).min(chunk) as usize];
            let r = f.read_exact(&mut buf).await.map(|_| (o, buf));
            Some((r, (f, o + chunk)))
        });
        let mut writes = Box::pin(
            chunks
                .map(|c| async {
                    let (o, buf) = c.map_err(|e| local_err(&item.local, e))?;
                    let n = buf.len() as u64;
                    fs.write(&dst, o, buf).await.map(|_| n)
                })
                .buffered(IN_FLIGHT),
        );
        let mut r = Ok(());
        while let Some(w) = writes.next().await {
            if let Err(e) = Self::check(ctl) {
                r = Err(e);
                break;
            }
            match w {
                Ok(n) => self.progress(id, i, n),
                Err(e) => {
                    r = Err(e.into());
                    break;
                }
            }
        }
        drop(writes);
        let closed = fs.close(dst).await;
        r?;
        closed.map_err(Stop::from)
    }
}

fn size_mismatch(p: &[u8]) -> FsError {
    FsError::new(
        p,
        Reason::Other("The copy does not have the size of the source".into()),
    )
}

/// `len` bytes at `offset`, asking again after a short read; fewer only at the end of the file.
async fn read_full<F: FileSession>(
    fs: &F,
    f: &F::File,
    offset: u64,
    len: u32,
) -> FsResult<Vec<u8>> {
    let mut out = fs.read(f, offset, len).await?;
    while out.len() < len as usize {
        let more = fs
            .read(f, offset + out.len() as u64, len - out.len() as u32)
            .await?;
        if more.is_empty() {
            break;
        }
        out.extend(more);
    }
    Ok(out)
}

async fn remote_exists<F: FileSession>(fs: &F, p: &[u8]) -> FsResult<bool> {
    match fs.stat(p, false).await {
        Ok(_) => Ok(true),
        Err(e) if e.reason == Reason::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

async fn free_local(p: &Path) -> PathBuf {
    let name = os_bytes(p.file_name().unwrap_or_default());
    for n in 1..10_000 {
        let c = p.with_file_name(os_from(numbered(&name, n)));
        if tokio::fs::symlink_metadata(&c).await.is_err() {
            return c;
        }
    }
    p.to_owned()
}

async fn free_remote<F: FileSession>(fs: &F, p: &[u8]) -> FsResult<Vec<u8>> {
    let name = sftp::basename(p);
    let dir = &p[..p.len() - name.len()];
    for n in 1..10_000 {
        let c = [dir, &numbered(name, n)].concat();
        if !remote_exists(fs, &c).await? {
            return Ok(c);
        }
    }
    Ok(p.to_vec())
}

fn file_item(remote: Vec<u8>, local: PathBuf, size: u64, mtime: u32) -> Item {
    Item {
        remote,
        local,
        dir: false,
        size,
        mtime,
        done: 0,
        finished: false,
        overwrite: false,
    }
}

fn dir_item(remote: Vec<u8>, local: PathBuf) -> Item {
    Item {
        dir: true,
        ..file_item(remote, local, 0, 0)
    }
}

/// A local path made of `base` and one safe component: it cannot leave `base`.
fn under(base: &Path, remote_name: &[u8]) -> FsResult<PathBuf> {
    let p = base.join(local_name(remote_name));
    let ok = p.parent() == Some(base)
        && p.components()
            .next_back()
            .is_some_and(|c| matches!(c, Component::Normal(_)));
    if ok {
        Ok(p)
    } else {
        Err(FsError::new(
            remote_name,
            Reason::Other("This name cannot be saved here".into()),
        ))
    }
}

/// What a download of `remote` into the folder `into` copies. Links inside folders are
/// followed only to files, so a link loop cannot make the walk endless.
async fn scan_remote<F: FileSession>(fs: &F, remote: &[u8], into: &Path) -> FsResult<Vec<Item>> {
    let top = fs.stat(remote, true).await?;
    let local = under(into, sftp::basename(remote))?;
    if top.kind != Kind::Dir {
        return Ok(vec![file_item(
            remote.to_vec(),
            local,
            top.size,
            top.modified.unwrap_or(0),
        )]);
    }
    let mut items = vec![dir_item(remote.to_vec(), local.clone())];
    let mut todo = vec![(remote.to_vec(), local)];
    while let Some((rdir, ldir)) = todo.pop() {
        let mut entries = Vec::new();
        fs.list(&rdir, &mut |b| entries.extend(b)).await?;
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        for e in entries {
            let r = sftp::join(&rdir, &e.name);
            let l = under(&ldir, &e.name)?;
            match e.kind {
                Kind::Dir => {
                    items.push(dir_item(r.clone(), l.clone()));
                    todo.push((r, l));
                }
                Kind::File => items.push(file_item(r, l, e.size, e.modified.unwrap_or(0))),
                Kind::Link => {
                    if let Ok(t) = fs.stat(&r, true).await
                        && t.kind == Kind::File
                    {
                        items.push(file_item(r, l, t.size, t.modified.unwrap_or(0)));
                    }
                }
                Kind::Other => {}
            }
        }
    }
    Ok(items)
}

/// What an upload of the local `path` into the remote folder `into` copies.
fn scan_local(path: &Path, into: &[u8]) -> FsResult<Vec<Item>> {
    let meta = std::fs::metadata(path).map_err(|e| local_err(path, e))?;
    let name = os_bytes(path.file_name().unwrap_or_default());
    let remote = sftp::join(into, &name);
    if !meta.is_dir() {
        return Ok(vec![file_item(
            remote,
            path.to_owned(),
            meta.len(),
            secs(meta.modified()),
        )]);
    }
    let mut items = vec![dir_item(remote.clone(), path.to_owned())];
    let mut todo = vec![(path.to_owned(), remote)];
    while let Some((ldir, rdir)) = todo.pop() {
        let mut entries: Vec<_> = std::fs::read_dir(&ldir)
            .map_err(|e| local_err(&ldir, e))?
            .filter_map(Result::ok)
            .collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let l = e.path();
            let r = sftp::join(&rdir, &os_bytes(&e.file_name()));
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                items.push(dir_item(r.clone(), l.clone()));
                todo.push((l, r));
            } else if let Ok(m) = std::fs::metadata(&l)
                && m.is_file()
            {
                // A link to a folder is skipped; one to a file is copied as the file.
                items.push(file_item(r, l, m.len(), secs(m.modified())));
            }
        }
    }
    Ok(items)
}

#[cfg(all(test, unix))]
mod tests;
