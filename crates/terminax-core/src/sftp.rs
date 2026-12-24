//! File-style Sessions (ADR 0008). [`FileSession`] is what the File Panel and the Transfer
//! Queue talk to; [`SftpSession`] speaks SFTP on a second channel of an SSH Session's
//! connection, so it needs no second login and ends when that Session hangs up.
//!
//! Remote paths are bytes, exactly as the server sent them: they need not be UTF-8, and they
//! are never joined with local paths. They cross to the UI as strings through [`path_to_ui`]
//! and come back through [`path_from_ui`], losslessly.

use std::fmt;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use futures::stream::{self, StreamExt};
use russh::ChannelMsg;
use russh_sftp::client::RawSftpSession;
use russh_sftp::client::error::Error as SftpError;
use russh_sftp::client::rawsession::Limits;
use russh_sftp::protocol::{FileAttributes, FileType, OpenFlags, SftpHandle, StatusCode};
use serde::Serialize;

use crate::ssh::Link;

/// Why a file operation failed. Shown to the user, never as a raw protocol code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    PermissionDenied,
    NotFound,
    Exists,
    /// Also a server that stopped answering: either way the Session has to reconnect.
    ConnectionLost,
    NoSftp,
    /// Writing past the start of an existing file was refused (FTP `APPE`): an upload can only
    /// start over.
    NoAppend,
    /// The server's own words, cleaned of control characters.
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FsError {
    pub path: Vec<u8>,
    pub reason: Reason,
}

pub type FsResult<T> = std::result::Result<T, FsError>;

impl FsError {
    pub fn new(path: &[u8], reason: Reason) -> Self {
        FsError {
            path: path.to_vec(),
            reason,
        }
    }

    fn kind(&self) -> &'static str {
        match self.reason {
            Reason::PermissionDenied => "permission-denied",
            Reason::NotFound => "not-found",
            Reason::Exists => "exists",
            Reason::ConnectionLost => "connection-lost",
            Reason::NoSftp => "no-sftp",
            Reason::NoAppend => "no-append",
            Reason::Other(_) => "other",
        }
    }
}

impl fmt::Display for FsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let p = display(&self.path);
        match &self.reason {
            Reason::PermissionDenied => write!(f, "Permission denied on {p}"),
            Reason::NotFound => write!(f, "{p} does not exist"),
            Reason::Exists => write!(f, "{p} already exists"),
            Reason::ConnectionLost => write!(f, "The connection was lost"),
            Reason::NoSftp => write!(f, "This server does not offer SFTP"),
            Reason::NoAppend => write!(f, "This server cannot resume uploads: {p}"),
            Reason::Other(m) if p.is_empty() => write!(f, "{m}"),
            Reason::Other(m) => write!(f, "{m}: {p}"),
        }
    }
}

impl std::error::Error for FsError {}

/// `{ kind, path, message }`, the path in its UI form.
impl Serialize for FsError {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut st = s.serialize_struct("FsError", 3)?;
        st.serialize_field("kind", self.kind())?;
        st.serialize_field("path", &path_to_ui(&self.path))?;
        st.serialize_field("message", &self.to_string())?;
        st.end()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Dir,
    File,
    Link,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Entry {
    #[serde(serialize_with = "ser_path")]
    pub name: Vec<u8>,
    pub kind: Kind,
    pub size: u64,
    /// Seconds since the Unix epoch.
    pub modified: Option<u32>,
    /// Permission bits (`0o7777`), when the server says.
    pub mode: Option<u32>,
    /// Where a link points, as the server stores it. Following it is a separate step.
    #[serde(serialize_with = "ser_opt_path")]
    pub target: Option<Vec<u8>>,
}

fn ser_path<S: serde::Serializer>(p: &[u8], s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&path_to_ui(p))
}

fn ser_opt_path<S: serde::Serializer>(p: &Option<Vec<u8>>, s: S) -> Result<S::Ok, S::Error> {
    match p {
        Some(p) => s.serialize_some(&path_to_ui(p)),
        None => s.serialize_none(),
    }
}

/// Bytes that are not UTF-8 (and the code points used for them) travel as U+10FF00 + byte.
const ESC: u32 = 0x10_FF00;

fn esc(b: u8) -> char {
    char::from_u32(ESC + u32::from(b)).expect("U+10FF00..=U+10FFFF are chars")
}

/// A remote path as a JSON-safe string; [`path_from_ui`] gives back the same bytes.
pub fn path_to_ui(b: &[u8]) -> String {
    let mut out = String::with_capacity(b.len());
    for chunk in b.utf8_chunks() {
        for c in chunk.valid().chars() {
            if u32::from(c) >= ESC {
                let mut buf = [0; 4];
                c.encode_utf8(&mut buf)
                    .bytes()
                    .for_each(|x| out.push(esc(x)));
            } else {
                out.push(c);
            }
        }
        chunk.invalid().iter().for_each(|&x| out.push(esc(x)));
    }
    out
}

pub fn path_from_ui(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    for c in s.chars() {
        match u32::from(c).checked_sub(ESC) {
            Some(b) => out.push(b as u8),
            None => out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes()),
        }
    }
    out
}

/// For messages: invalid UTF-8 shows as U+FFFD.
pub fn display(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// `dir/name`, with one `/` between them.
pub fn join(dir: &[u8], name: &[u8]) -> Vec<u8> {
    let mut p = dir.to_vec();
    if !p.is_empty() && !p.ends_with(b"/") {
        p.push(b'/');
    }
    p.extend_from_slice(name);
    p
}

/// The last component of `path`.
pub fn basename(path: &[u8]) -> &[u8] {
    let trimmed = match path.iter().rposition(|&b| b != b'/') {
        Some(end) => &path[..=end],
        None => return path,
    };
    match trimmed.iter().rposition(|&b| b == b'/') {
        Some(i) => &trimmed[i + 1..],
        None => trimmed,
    }
}

/// A file-style Session: SFTP now, FTP/FTPS later (M4). Every method can be called while
/// others are in flight, which is how transfers keep many requests outstanding.
pub trait FileSession: Send + Sync + 'static {
    type File: Send + Sync + 'static;

    /// The entries of `dir` in batches as they arrive (the first at once), without `.` and `..`.
    fn list(
        &self,
        dir: &[u8],
        batch: &mut (dyn FnMut(Vec<Entry>) + Send),
    ) -> impl Future<Output = FsResult<()>> + Send;
    /// With `follow`, a link reports what it points to; without, the link itself and its target.
    fn stat(&self, path: &[u8], follow: bool) -> impl Future<Output = FsResult<Entry>> + Send;
    fn realpath(&self, path: &[u8]) -> impl Future<Output = FsResult<Vec<u8>>> + Send;
    fn open_read(&self, path: &[u8]) -> impl Future<Output = FsResult<Self::File>> + Send;
    /// `fresh` creates a new file with the server's default permissions (its umask applies)
    /// and fails if anything, even a link, has the name; otherwise the file must exist.
    fn open_write(
        &self,
        path: &[u8],
        fresh: bool,
    ) -> impl Future<Output = FsResult<Self::File>> + Send;
    /// Up to `len` bytes at `offset`; empty at the end of the file.
    fn read(
        &self,
        file: &Self::File,
        offset: u64,
        len: u32,
    ) -> impl Future<Output = FsResult<Vec<u8>>> + Send;
    fn write(
        &self,
        file: &Self::File,
        offset: u64,
        data: Vec<u8>,
    ) -> impl Future<Output = FsResult<()>> + Send;
    fn close(&self, file: Self::File) -> impl Future<Output = FsResult<()>> + Send;
    /// Without `overwrite`, fails with [`Reason::Exists`] when `to` is there.
    fn rename(
        &self,
        from: &[u8],
        to: &[u8],
        overwrite: bool,
    ) -> impl Future<Output = FsResult<()>> + Send;
    fn remove_file(&self, path: &[u8]) -> impl Future<Output = FsResult<()>> + Send;
    /// An empty folder.
    fn remove_dir(&self, path: &[u8]) -> impl Future<Output = FsResult<()>> + Send;
    fn mkdir(&self, path: &[u8]) -> impl Future<Output = FsResult<()>> + Send;
    fn chmod(&self, path: &[u8], mode: u32) -> impl Future<Output = FsResult<()>> + Send;
    /// Seconds since the Unix epoch.
    fn set_modified(&self, path: &[u8], mtime: u32) -> impl Future<Output = FsResult<()>> + Send;
    /// The most bytes one read or write request carries.
    fn chunk(&self) -> u32;
}

/// The size of one SFTP read or write (ADR 0008), lowered to what the server allows.
pub const MAX_CHUNK: u32 = 256 * 1024;
/// Every SFTP server takes 32 KiB; used when one does not announce its limits.
const SAFE_CHUNK: u32 = 32 * 1024;
const OPEN_TIMEOUT: Duration = Duration::from_secs(15);
/// Entries gathered before the next batch goes out (the first goes at once).
const BATCH: usize = 2000;

pub struct SftpSession {
    raw: Arc<RawSftpSession>,
    chunk: u32,
    posix_rename: bool,
}

pub struct SftpFile {
    handle: SftpHandle,
    path: Vec<u8>,
}

fn lost(path: &[u8]) -> FsError {
    FsError::new(path, Reason::ConnectionLost)
}

/// Strip control characters: a hostile server could send escape sequences.
fn clean(m: &str) -> String {
    let m: String = m.chars().filter(|c| !c.is_control()).take(200).collect();
    m.trim().to_owned()
}

fn fail(path: &[u8], e: SftpError) -> FsError {
    let reason = match e {
        SftpError::Status(s) => match s.status_code {
            StatusCode::NoSuchFile => Reason::NotFound,
            StatusCode::PermissionDenied => Reason::PermissionDenied,
            StatusCode::NoConnection | StatusCode::ConnectionLost => Reason::ConnectionLost,
            StatusCode::OpUnsupported => Reason::Other("The server does not support this".into()),
            _ => {
                let m = clean(&s.error_message);
                Reason::Other(if m.is_empty() || m == "Failure" {
                    "The server refused".into()
                } else {
                    m
                })
            }
        },
        SftpError::Limited(m) => Reason::Other(clean(&m)),
        // I/O errors, timeouts, a closed channel: the Session is gone or not answering.
        _ => Reason::ConnectionLost,
    };
    FsError::new(path, reason)
}

fn is_eof(e: &SftpError) -> bool {
    matches!(e, SftpError::Status(s) if s.status_code == StatusCode::Eof)
}

fn entry(name: Vec<u8>, a: &FileAttributes) -> Entry {
    let kind = match a.permissions.map(|_| a.file_type()) {
        Some(FileType::Dir) => Kind::Dir,
        Some(FileType::File) => Kind::File,
        Some(FileType::Symlink) => Kind::Link,
        _ => Kind::Other,
    };
    Entry {
        name,
        kind,
        size: a.size.unwrap_or(0),
        modified: a.mtime,
        mode: a.permissions.map(|p| p & 0o7777),
        target: None,
    }
}

async fn list_all<F: FileSession>(fs: &F, dir: &[u8]) -> FsResult<Vec<Entry>> {
    let mut all = Vec::new();
    fs.list(dir, &mut |b| all.extend(b)).await?;
    Ok(all)
}

/// How many entries are under `dir`, at every depth, not following links; `None` past `limit`.
/// Only folder names are kept while counting. shortcut: one huge folder is still listed to its
/// end before the limit is checked; stop the listing early if that ever matters.
pub async fn count<F: FileSession>(fs: &F, dir: &[u8], limit: u64) -> FsResult<Option<u64>> {
    let mut n = 0u64;
    let mut todo = vec![dir.to_vec()];
    while let Some(d) = todo.pop() {
        let mut dirs = Vec::new();
        fs.list(&d, &mut |b| {
            n += b.len() as u64;
            dirs.extend(
                b.into_iter()
                    .filter(|e| e.kind == Kind::Dir)
                    .map(|e| e.name),
            );
        })
        .await?;
        if n > limit {
            return Ok(None);
        }
        todo.extend(dirs.iter().map(|name| join(&d, name)));
    }
    Ok(Some(n))
}

/// Remove `dir` and everything in it, depth first. Keeps going past failures; returns what
/// could not be removed, in the order it was tried. A link is removed, never followed: the
/// kinds come from the listing (lstat). shortcut: SFTP v3 has no openat, so a folder swapped
/// for a link between its listing and its removal is not caught; fine for a user's own files.
pub async fn remove_tree<F: FileSession>(fs: &F, dir: &[u8]) -> Vec<FsError> {
    // `dir` itself may be a link to a folder: remove the link only.
    match fs.stat(dir, false).await {
        Ok(e) if e.kind != Kind::Dir => {
            return fs.remove_file(dir).await.err().into_iter().collect();
        }
        Ok(_) => {}
        Err(e) => return vec![e],
    }
    let mut left = Vec::new();
    // (folder, listed yet)
    let mut stack = vec![(dir.to_vec(), false)];
    while let Some((d, listed)) = stack.pop() {
        if listed {
            if let Err(e) = fs.remove_dir(&d).await {
                left.push(e);
            }
            continue;
        }
        stack.push((d.clone(), true));
        match list_all(fs, &d).await {
            Ok(entries) => {
                for e in entries {
                    let p = join(&d, &e.name);
                    if e.kind == Kind::Dir {
                        stack.push((p, false));
                    } else if let Err(e) = fs.remove_file(&p).await {
                        left.push(e);
                    }
                }
            }
            Err(e) => left.push(e),
        }
        if left
            .last()
            .is_some_and(|e| e.reason == Reason::ConnectionLost)
        {
            break;
        }
    }
    left
}

/// Open the SFTP subsystem on `link`'s connection.
pub async fn open(link: &Link) -> FsResult<SftpSession> {
    let mut ch = link.0.channel_open_session().await.map_err(|_| lost(b""))?;
    ch.request_subsystem(true, "sftp")
        .await
        .map_err(|_| lost(b""))?;
    loop {
        match tokio::time::timeout(OPEN_TIMEOUT, ch.wait()).await {
            Ok(Some(ChannelMsg::Success)) => break,
            Ok(Some(ChannelMsg::Failure | ChannelMsg::Close | ChannelMsg::Eof)) => {
                return Err(FsError::new(b"", Reason::NoSftp));
            }
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => return Err(lost(b"")),
        }
    }
    let cfg = russh_sftp::client::Config {
        // A read reply carries a full chunk plus its header.
        max_packet_len: MAX_CHUNK + 8 * 1024,
        request_timeout_secs: 30,
        ..Default::default()
    };
    let mut raw = RawSftpSession::new_with_config(ch.into_stream(), cfg);
    let version = tokio::time::timeout(OPEN_TIMEOUT, raw.init())
        .await
        .map_err(|_| lost(b""))?
        .map_err(|e| fail(b"", e))?;
    let has = |name: &str| version.extensions.contains_key(name);
    let mut chunk = SAFE_CHUNK;
    if has("limits@openssh.com")
        && let Ok(l) = raw.limits().await
    {
        let limits = Limits::from(l);
        chunk = [
            limits.read_len,
            limits.write_len,
            // Room for a write request's own header.
            limits.packet_len.map(|p| p.saturating_sub(1024)),
        ]
        .into_iter()
        .flatten()
        .fold(u64::from(MAX_CHUNK), u64::min)
        .max(1) as u32;
        raw.set_limits(limits);
    }
    Ok(SftpSession {
        raw: Arc::new(raw),
        chunk,
        posix_rename: has("posix-rename@openssh.com"),
    })
}

impl SftpSession {
    async fn readlink(&self, path: &[u8]) -> Option<Vec<u8>> {
        let name = self.raw.readlink(path).await.ok()?;
        name.files
            .into_iter()
            .next()
            .map(|f| f.filename.into_bytes())
    }

    /// Entries from one READDIR reply, with link targets read (several at once).
    async fn entries(&self, dir: &[u8], files: Vec<russh_sftp::protocol::File>) -> Vec<Entry> {
        let mut out: Vec<Entry> = files
            .into_iter()
            .filter(|f| f.filename != "." && f.filename != "..")
            .map(|f| entry(f.filename.into_bytes(), &f.attrs))
            .collect();
        let links: Vec<(usize, Vec<u8>)> = out
            .iter()
            .enumerate()
            .filter(|(_, e)| e.kind == Kind::Link)
            .map(|(i, e)| (i, join(dir, &e.name)))
            .collect();
        let targets: Vec<(usize, Option<Vec<u8>>)> = stream::iter(links)
            .map(|(i, p)| async move { (i, self.readlink(&p).await) })
            .buffered(16)
            .collect()
            .await;
        for (i, t) in targets {
            out[i].target = t;
        }
        out
    }

    fn setstat(&self, path: &[u8], attrs: FileAttributes) -> impl Future<Output = FsResult<()>> {
        let raw = self.raw.clone();
        let path = path.to_vec();
        async move {
            raw.setstat(path.clone(), attrs)
                .await
                .map(drop)
                .map_err(|e| fail(&path, e))
        }
    }
}

fn no_attrs() -> FileAttributes {
    FileAttributes {
        size: None,
        uid: None,
        user: None,
        gid: None,
        group: None,
        permissions: None,
        atime: None,
        mtime: None,
    }
}

impl FileSession for SftpSession {
    type File = SftpFile;

    async fn list(&self, dir: &[u8], batch: &mut (dyn FnMut(Vec<Entry>) + Send)) -> FsResult<()> {
        let h = self
            .raw
            .opendir(dir)
            .await
            .map_err(|e| fail(dir, e))?
            .handle;
        let mut pending = Vec::new();
        let mut sent = false;
        let result = loop {
            match self.raw.readdir(h.clone()).await {
                Ok(name) => {
                    pending.extend(self.entries(dir, name.files).await);
                    if !pending.is_empty() && (!sent || pending.len() >= BATCH) {
                        sent = true;
                        batch(std::mem::take(&mut pending));
                    }
                }
                Err(e) if is_eof(&e) => break Ok(()),
                Err(e) => break Err(fail(dir, e)),
            }
        };
        let _ = self.raw.close(h).await;
        if !pending.is_empty() {
            batch(pending);
        }
        result
    }

    async fn stat(&self, path: &[u8], follow: bool) -> FsResult<Entry> {
        let attrs = if follow {
            self.raw.stat(path).await
        } else {
            self.raw.lstat(path).await
        }
        .map_err(|e| fail(path, e))?
        .attrs;
        let mut e = entry(basename(path).to_vec(), &attrs);
        if e.kind == Kind::Link {
            e.target = self.readlink(path).await;
        }
        Ok(e)
    }

    async fn realpath(&self, path: &[u8]) -> FsResult<Vec<u8>> {
        let name = self.raw.realpath(path).await.map_err(|e| fail(path, e))?;
        name.files
            .into_iter()
            .next()
            .map(|f| f.filename.into_bytes())
            .ok_or_else(|| FsError::new(path, Reason::NotFound))
    }

    async fn open_read(&self, path: &[u8]) -> FsResult<SftpFile> {
        let h = self
            .raw
            .open(path, OpenFlags::READ, no_attrs())
            .await
            .map_err(|e| fail(path, e))?;
        Ok(SftpFile {
            handle: h.handle,
            path: path.to_vec(),
        })
    }

    async fn open_write(&self, path: &[u8], fresh: bool) -> FsResult<SftpFile> {
        let mut flags = OpenFlags::WRITE;
        if fresh {
            flags |= OpenFlags::CREATE | OpenFlags::EXCLUDE;
        }
        let h = self
            .raw
            .open(path, flags, no_attrs())
            .await
            .map_err(|e| fail(path, e))?;
        Ok(SftpFile {
            handle: h.handle,
            path: path.to_vec(),
        })
    }

    async fn read(&self, file: &SftpFile, offset: u64, len: u32) -> FsResult<Vec<u8>> {
        match self.raw.read(file.handle.clone(), offset, len).await {
            Ok(d) => Ok(d.data),
            Err(e) if is_eof(&e) => Ok(Vec::new()),
            Err(e) => Err(fail(&file.path, e)),
        }
    }

    async fn write(&self, file: &SftpFile, offset: u64, data: Vec<u8>) -> FsResult<()> {
        self.raw
            .write(file.handle.clone(), offset, data)
            .await
            .map(drop)
            .map_err(|e| fail(&file.path, e))
    }

    async fn close(&self, file: SftpFile) -> FsResult<()> {
        self.raw
            .close(file.handle)
            .await
            .map(drop)
            .map_err(|e| fail(&file.path, e))
    }

    async fn rename(&self, from: &[u8], to: &[u8], overwrite: bool) -> FsResult<()> {
        if !overwrite {
            if self.raw.lstat(to).await.is_ok() {
                return Err(FsError::new(to, Reason::Exists));
            }
        } else if self.posix_rename {
            return self
                .raw
                .posix_rename(from, to)
                .await
                .map(drop)
                .map_err(|e| fail(from, e));
        } else {
            match self.raw.remove(to).await.map_err(|e| fail(to, e)) {
                Err(e) if e.reason != Reason::NotFound => return Err(e),
                _ => {}
            }
        }
        self.raw
            .rename(from, to)
            .await
            .map(drop)
            .map_err(|e| fail(from, e))
    }

    async fn remove_file(&self, path: &[u8]) -> FsResult<()> {
        self.raw
            .remove(path)
            .await
            .map(drop)
            .map_err(|e| fail(path, e))
    }

    async fn remove_dir(&self, path: &[u8]) -> FsResult<()> {
        self.raw
            .rmdir(path)
            .await
            .map(drop)
            .map_err(|e| fail(path, e))
    }

    async fn mkdir(&self, path: &[u8]) -> FsResult<()> {
        match self.raw.mkdir(path, no_attrs()).await {
            Ok(_) => Ok(()),
            Err(e) => {
                let err = fail(path, e);
                // SFTP v3 has no "exists" code; OpenSSH answers a generic failure.
                if matches!(err.reason, Reason::Other(_)) && self.raw.lstat(path).await.is_ok() {
                    return Err(FsError::new(path, Reason::Exists));
                }
                Err(err)
            }
        }
    }

    async fn chmod(&self, path: &[u8], mode: u32) -> FsResult<()> {
        self.setstat(
            path,
            FileAttributes {
                permissions: Some(mode & 0o7777),
                ..no_attrs()
            },
        )
        .await
    }

    async fn set_modified(&self, path: &[u8], mtime: u32) -> FsResult<()> {
        self.setstat(
            path,
            FileAttributes {
                atime: Some(mtime),
                mtime: Some(mtime),
                ..no_attrs()
            },
        )
        .await
    }

    fn chunk(&self) -> u32 {
        self.chunk
    }
}

#[cfg(all(test, unix))]
pub(crate) mod fixture;

#[cfg(all(test, unix))]
pub(crate) mod tests;
