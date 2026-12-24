//! A File Session of either kind: SFTP beside an SSH Pane, or FTP/FTPS in its own Tab. The File
//! Panel and the Transfer Queue hold this, so neither needs protocol-specific code.

use crate::ftp::{FtpFile, FtpSession};
use crate::sftp::{Entry, FileSession, FsError, FsResult, Reason, SftpFile, SftpSession};

pub enum Remote {
    Sftp(SftpSession),
    Ftp(FtpSession),
}

pub enum RemoteFile {
    Sftp(SftpFile),
    /// Boxed: an FTP file carries its own connection state.
    Ftp(Box<FtpFile>),
}

/// A file opened by one kind of Session handed to the other; never happens.
fn mixed(path: &[u8]) -> FsError {
    FsError::new(path, Reason::Other("file from another Session".into()))
}

macro_rules! each {
    ($self:ident, $s:ident => $e:expr) => {
        match $self {
            Remote::Sftp($s) => $e,
            Remote::Ftp($s) => $e,
        }
    };
}

impl Remote {
    /// See [`FtpSession::forget_password`]; an SFTP Session holds no password.
    pub fn forget_password(&self) {
        if let Remote::Ftp(s) = self {
            s.forget_password();
        }
    }
}

impl FileSession for Remote {
    type File = RemoteFile;

    async fn list(&self, dir: &[u8], batch: &mut (dyn FnMut(Vec<Entry>) + Send)) -> FsResult<()> {
        each!(self, s => s.list(dir, batch).await)
    }
    async fn stat(&self, path: &[u8], follow: bool) -> FsResult<Entry> {
        each!(self, s => s.stat(path, follow).await)
    }
    async fn realpath(&self, path: &[u8]) -> FsResult<Vec<u8>> {
        each!(self, s => s.realpath(path).await)
    }
    async fn open_read(&self, path: &[u8]) -> FsResult<RemoteFile> {
        match self {
            Remote::Sftp(s) => s.open_read(path).await.map(RemoteFile::Sftp),
            Remote::Ftp(s) => s
                .open_read(path)
                .await
                .map(|f| RemoteFile::Ftp(Box::new(f))),
        }
    }
    async fn open_write(&self, path: &[u8], fresh: bool) -> FsResult<RemoteFile> {
        match self {
            Remote::Sftp(s) => s.open_write(path, fresh).await.map(RemoteFile::Sftp),
            Remote::Ftp(s) => s
                .open_write(path, fresh)
                .await
                .map(|f| RemoteFile::Ftp(Box::new(f))),
        }
    }
    async fn read(&self, file: &RemoteFile, offset: u64, len: u32) -> FsResult<Vec<u8>> {
        match (self, file) {
            (Remote::Sftp(s), RemoteFile::Sftp(f)) => s.read(f, offset, len).await,
            (Remote::Ftp(s), RemoteFile::Ftp(f)) => s.read(f, offset, len).await,
            _ => Err(mixed(b"")),
        }
    }
    async fn write(&self, file: &RemoteFile, offset: u64, data: Vec<u8>) -> FsResult<()> {
        match (self, file) {
            (Remote::Sftp(s), RemoteFile::Sftp(f)) => s.write(f, offset, data).await,
            (Remote::Ftp(s), RemoteFile::Ftp(f)) => s.write(f, offset, data).await,
            _ => Err(mixed(b"")),
        }
    }
    async fn close(&self, file: RemoteFile) -> FsResult<()> {
        match (self, file) {
            (Remote::Sftp(s), RemoteFile::Sftp(f)) => s.close(f).await,
            (Remote::Ftp(s), RemoteFile::Ftp(f)) => s.close(*f).await,
            _ => Err(mixed(b"")),
        }
    }
    async fn rename(&self, from: &[u8], to: &[u8], overwrite: bool) -> FsResult<()> {
        each!(self, s => s.rename(from, to, overwrite).await)
    }
    async fn remove_file(&self, path: &[u8]) -> FsResult<()> {
        each!(self, s => s.remove_file(path).await)
    }
    async fn remove_dir(&self, path: &[u8]) -> FsResult<()> {
        each!(self, s => s.remove_dir(path).await)
    }
    async fn mkdir(&self, path: &[u8]) -> FsResult<()> {
        each!(self, s => s.mkdir(path).await)
    }
    async fn chmod(&self, path: &[u8], mode: u32) -> FsResult<()> {
        each!(self, s => s.chmod(path, mode).await)
    }
    async fn set_modified(&self, path: &[u8], mtime: u32) -> FsResult<()> {
        each!(self, s => s.set_modified(path, mtime).await)
    }
    fn chunk(&self) -> u32 {
        each!(self, s => s.chunk())
    }
}
