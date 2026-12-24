//! The test SSH server's SFTP subsystem: a folder on disk served as `/`. Paths cannot climb
//! out of it. Listing a folder named `hostile` adds made-up entries with names no honest server
//! sends (`../escape.txt`, `/abs.txt`, `CON`, ...); reading any of them serves `hostile/payload`.

use std::collections::{HashMap, VecDeque};
use std::ffi::OsStr;
use std::fs::{self, FileTimes, OpenOptions};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use russh_sftp::protocol::{
    Attrs, Data, File, FileAttributes, Handle, Name, OpenFlags, SftpHandle, SftpString, Status,
    StatusCode, Version,
};
use russh_sftp::server::Handler;

pub const HOSTILE: &[&str] = &[
    "../escape.txt",
    "/abs.txt",
    "a\\b.txt",
    "C:evil.txt",
    "CON",
    "nul.txt",
    "..",
    "trailing. ",
];

enum Open {
    File(fs::File),
    Dir(VecDeque<Vec<File>>),
}

pub struct Fs {
    root: PathBuf,
    handles: HashMap<String, Open>,
    next: u64,
}

impl Fs {
    pub fn new(root: PathBuf) -> Self {
        Fs {
            root,
            handles: HashMap::new(),
            next: 0,
        }
    }

    /// The path as the client sees it: absolute, normalized, never above `/`.
    fn virt(path: &[u8]) -> Vec<Vec<u8>> {
        let mut parts: Vec<Vec<u8>> = Vec::new();
        for c in path.split(|&b| b == b'/') {
            match c {
                b"" | b"." => {}
                b".." => {
                    parts.pop();
                }
                c => parts.push(c.to_vec()),
            }
        }
        parts
    }

    fn real(&self, path: &[u8]) -> PathBuf {
        // Every file under `hostile` is the payload, whatever its (made-up) name.
        let path = if path.starts_with(b"/hostile/") {
            b"/hostile/payload"
        } else {
            path
        };
        let mut p = self.root.clone();
        for c in Self::virt(path) {
            p.push(OsStr::from_bytes(&c));
        }
        p
    }

    fn handle(&mut self, open: Open) -> String {
        self.next += 1;
        let h = format!("h{}", self.next);
        self.handles.insert(h.clone(), open);
        h
    }
}

fn io(e: std::io::Error) -> StatusCode {
    match e.kind() {
        std::io::ErrorKind::NotFound => StatusCode::NoSuchFile,
        std::io::ErrorKind::PermissionDenied => StatusCode::PermissionDenied,
        _ => StatusCode::Failure,
    }
}

fn ok(id: u32) -> Status {
    Status {
        id,
        status_code: StatusCode::Ok,
        error_message: "Ok".into(),
        language_tag: "en-US".into(),
    }
}

fn attrs(p: &Path, follow: bool) -> Result<FileAttributes, StatusCode> {
    let m = if follow {
        fs::metadata(p)
    } else {
        fs::symlink_metadata(p)
    };
    Ok(FileAttributes::from(&m.map_err(io)?))
}

impl Handler for Fs {
    type Error = StatusCode;

    fn unimplemented(&self) -> StatusCode {
        StatusCode::OpUnsupported
    }

    async fn init(&mut self, _: u32, _: HashMap<String, String>) -> Result<Version, StatusCode> {
        Ok(Version::new())
    }

    async fn realpath(&mut self, id: u32, path: SftpString) -> Result<Name, StatusCode> {
        let mut v = b"/".to_vec();
        v.extend(Self::virt(&path).join(&b'/'));
        Ok(Name {
            id,
            files: vec![File::dummy(v)],
        })
    }

    async fn opendir(&mut self, id: u32, path: SftpString) -> Result<Handle, StatusCode> {
        let real = self.real(&path);
        let mut files = vec![File::dummy("."), File::dummy("..")];
        for e in fs::read_dir(&real).map_err(io)? {
            let e = e.map_err(io)?;
            let a = attrs(&e.path(), false)?;
            files.push(File::new(e.file_name().as_bytes(), a));
        }
        if Self::virt(&path).last().is_some_and(|n| n == b"hostile") {
            let a = attrs(&real.join("payload"), true)?;
            files.extend(HOSTILE.iter().map(|n| File::new(*n, a.clone())));
        }
        // About what OpenSSH sends per READDIR reply.
        let batches = files.chunks(100).map(<[File]>::to_vec).collect();
        let handle = self.handle(Open::Dir(batches));
        Ok(Handle {
            id,
            handle: handle.into(),
        })
    }

    async fn readdir(&mut self, id: u32, handle: SftpHandle) -> Result<Name, StatusCode> {
        let key = String::from_utf8_lossy(handle.as_bytes()).into_owned();
        match self.handles.get_mut(&key) {
            Some(Open::Dir(batches)) => match batches.pop_front() {
                Some(files) => Ok(Name { id, files }),
                None => Err(StatusCode::Eof),
            },
            _ => Err(StatusCode::Failure),
        }
    }

    async fn close(&mut self, id: u32, handle: SftpHandle) -> Result<Status, StatusCode> {
        let key = String::from_utf8_lossy(handle.as_bytes()).into_owned();
        self.handles.remove(&key);
        Ok(ok(id))
    }

    async fn open(
        &mut self,
        id: u32,
        filename: SftpString,
        pflags: OpenFlags,
        attrs: FileAttributes,
    ) -> Result<Handle, StatusCode> {
        let real = self.real(&filename);
        let mut o = OpenOptions::new();
        o.read(pflags.contains(OpenFlags::READ))
            .write(pflags.contains(OpenFlags::WRITE))
            .append(pflags.contains(OpenFlags::APPEND))
            .truncate(pflags.contains(OpenFlags::TRUNCATE));
        if pflags.contains(OpenFlags::CREATE) {
            if pflags.contains(OpenFlags::EXCLUDE) {
                o.create_new(true);
            } else {
                o.create(true);
            }
        }
        if let Some(mode) = attrs.permissions {
            o.mode(mode & 0o7777);
        }
        let f = o.open(real).map_err(io)?;
        let handle = self.handle(Open::File(f));
        Ok(Handle {
            id,
            handle: handle.into(),
        })
    }

    async fn read(
        &mut self,
        id: u32,
        handle: SftpHandle,
        offset: u64,
        len: u32,
    ) -> Result<Data, StatusCode> {
        let key = String::from_utf8_lossy(handle.as_bytes()).into_owned();
        let Some(Open::File(f)) = self.handles.get(&key) else {
            return Err(StatusCode::Failure);
        };
        let mut buf = vec![0; len as usize];
        let n = f.read_at(&mut buf, offset).map_err(io)?;
        if n == 0 {
            return Err(StatusCode::Eof);
        }
        buf.truncate(n);
        Ok(Data { id, data: buf })
    }

    async fn write(
        &mut self,
        id: u32,
        handle: SftpHandle,
        offset: u64,
        data: Vec<u8>,
    ) -> Result<Status, StatusCode> {
        let key = String::from_utf8_lossy(handle.as_bytes()).into_owned();
        let Some(Open::File(f)) = self.handles.get(&key) else {
            return Err(StatusCode::Failure);
        };
        f.write_all_at(&data, offset).map_err(io)?;
        Ok(ok(id))
    }

    async fn lstat(&mut self, id: u32, path: SftpString) -> Result<Attrs, StatusCode> {
        Ok(Attrs {
            id,
            attrs: attrs(&self.real(&path), false)?,
        })
    }

    async fn stat(&mut self, id: u32, path: SftpString) -> Result<Attrs, StatusCode> {
        Ok(Attrs {
            id,
            attrs: attrs(&self.real(&path), true)?,
        })
    }

    async fn setstat(
        &mut self,
        id: u32,
        path: SftpString,
        a: FileAttributes,
    ) -> Result<Status, StatusCode> {
        let real = self.real(&path);
        if let Some(mode) = a.permissions {
            fs::set_permissions(&real, fs::Permissions::from_mode(mode & 0o7777)).map_err(io)?;
        }
        if let Some(m) = a.mtime {
            let t = UNIX_EPOCH + Duration::from_secs(m.into());
            fs::File::open(&real)
                .and_then(|f| f.set_times(FileTimes::new().set_modified(t).set_accessed(t)))
                .map_err(io)?;
        }
        Ok(ok(id))
    }

    async fn remove(&mut self, id: u32, filename: SftpString) -> Result<Status, StatusCode> {
        fs::remove_file(self.real(&filename)).map_err(io)?;
        Ok(ok(id))
    }

    async fn mkdir(
        &mut self,
        id: u32,
        path: SftpString,
        _: FileAttributes,
    ) -> Result<Status, StatusCode> {
        fs::create_dir(self.real(&path)).map_err(io)?;
        Ok(ok(id))
    }

    async fn rmdir(&mut self, id: u32, path: SftpString) -> Result<Status, StatusCode> {
        fs::remove_dir(self.real(&path)).map_err(io)?;
        Ok(ok(id))
    }

    /// SFTP v3: an existing target is a failure, like OpenSSH.
    async fn rename(
        &mut self,
        id: u32,
        oldpath: SftpString,
        newpath: SftpString,
    ) -> Result<Status, StatusCode> {
        let to = self.real(&newpath);
        if fs::symlink_metadata(&to).is_ok() {
            return Err(StatusCode::Failure);
        }
        fs::rename(self.real(&oldpath), to).map_err(io)?;
        Ok(ok(id))
    }

    async fn readlink(&mut self, id: u32, path: SftpString) -> Result<Name, StatusCode> {
        let t = fs::read_link(self.real(&path)).map_err(io)?;
        Ok(Name {
            id,
            files: vec![File::dummy(t.as_os_str().as_bytes())],
        })
    }
}
