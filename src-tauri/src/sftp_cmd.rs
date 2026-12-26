//! SFTP commands for the File Panel (ADR 0008). An SFTP Session is opened on an SSH Session's
//! own connection and is gone when that Session closes. Paths travel in the lossless UI form
//! of `sftp::path_to_ui` and are only ever handed back to the same server.

use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::State;
use tauri::ipc::{Channel, InvokeResponseBody};
use terminax_core::remote::Remote;
use terminax_core::sftp::{
    self, Entry, FileSession, FsError, FsResult, Reason, path_from_ui, path_to_ui,
};
use terminax_core::ssh;

use crate::Sessions;
use crate::transfer_cmd::Transfers;

#[derive(Default)]
pub struct Sftps {
    /// By id: the SSH Session an SFTP Session rides on (0 for FTP, which has none), the File
    /// Session, and the server it reaches.
    pub(crate) live: Mutex<HashMap<u32, Live>>,
}

/// (SSH Session id or 0, File Session, `user@host:port` or `ftp://user@host:port`)
pub(crate) type Live = (u32, Arc<Remote>, String);

impl Sftps {
    /// Forget every SFTP Session on `session` (it is closing).
    /// Returns the ids of the SFTP Sessions forgotten.
    pub(crate) fn drop_session(&self, session: u32) -> Vec<u32> {
        let mut gone = Vec::new();
        self.live.lock().unwrap().retain(|id, (s, ..)| {
            let keep = *s != session;
            if !keep {
                gone.push(*id);
            }
            keep
        });
        gone
    }

    /// Ids come from the Sessions' counter: a Pane holds an FTP File Session's id where an SSH
    /// Session's would be, and the two must never name each other.
    pub(crate) fn add(&self, sessions: &Sessions, live: Live) -> u32 {
        let id = sessions.next.fetch_add(1, Ordering::Relaxed) + 1;
        self.live.lock().unwrap().insert(id, live);
        id
    }

    fn get(&self, id: u32) -> FsResult<Arc<Remote>> {
        self.live
            .lock()
            .unwrap()
            .get(&id)
            .map(|(_, s, _)| s.clone())
            .ok_or_else(|| FsError::new(b"", Reason::ConnectionLost))
    }
}

/// Run on the SSH runtime, which drives the connection.
async fn on_ssh<T: Send + 'static>(
    f: impl Future<Output = FsResult<T>> + Send + 'static,
) -> FsResult<T> {
    ssh::runtime()
        .spawn(f)
        .await
        .unwrap_or_else(|_| Err(FsError::new(b"", Reason::ConnectionLost)))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Opened {
    pub(crate) id: u32,
    /// Where the server puts us: the home folder.
    pub(crate) home: String,
    /// Why Permissions… cannot work here, when the server said so up front (FTP).
    pub(crate) no_chmod: Option<&'static str>,
}

#[tauri::command]
pub async fn sftp_open(
    sessions: State<'_, Sessions>,
    sftps: State<'_, Sftps>,
    session_id: u32,
) -> Result<Opened, FsError> {
    let (link, dest) = sessions
        .links
        .lock()
        .unwrap()
        .get(&session_id)
        .cloned()
        .ok_or_else(|| FsError::new(b"", Reason::Other("Files need an SSH Session".into())))?;
    let (s, home) = on_ssh(async move {
        let s = sftp::open(&link).await?;
        let home = s.realpath(b".").await?;
        Ok((s, home))
    })
    .await?;
    // The Session may have closed while SFTP was opening.
    if !sessions.links.lock().unwrap().contains_key(&session_id) {
        return Err(FsError::new(b"", Reason::ConnectionLost));
    }
    let id = sftps.add(&sessions, (session_id, Arc::new(Remote::Sftp(s)), dest));
    Ok(Opened {
        id,
        home: path_to_ui(&home),
        no_chmod: None,
    })
}

#[tauri::command]
pub fn sftp_close(
    sftps: State<'_, Sftps>,
    transfers: State<'_, Transfers>,
    edits: State<'_, crate::edit_cmd::Edits>,
    id: u32,
) {
    edits.close_sftp(id);
    let gone = sftps.live.lock().unwrap().remove(&id);
    // An FTP Session has no SSH Session whose end closes it: wipe its password and let the
    // queue drop it, so it does not outlive its Tab.
    if let Some((0, fs, _)) = gone {
        fs.forget_password();
        transfers.detach_fs(&fs);
    }
}

/// Batches of entries go out on `on_batch` as they arrive (the first at once).
#[tauri::command]
pub async fn sftp_list(
    sftps: State<'_, Sftps>,
    id: u32,
    path: String,
    on_batch: Channel<InvokeResponseBody>,
) -> Result<(), FsError> {
    let s = sftps.get(id)?;
    on_ssh(async move {
        let dir = path_from_ui(&path);
        s.list(&dir, &mut |b: Vec<Entry>| {
            if let Ok(json) = serde_json::to_string(&b) {
                let _ = on_batch.send(InvokeResponseBody::Json(json));
            }
        })
        .await
    })
    .await
}

#[tauri::command]
pub async fn sftp_stat(
    sftps: State<'_, Sftps>,
    id: u32,
    path: String,
    follow: bool,
) -> Result<Entry, FsError> {
    let s = sftps.get(id)?;
    on_ssh(async move { s.stat(&path_from_ui(&path), follow).await }).await
}

#[tauri::command]
pub async fn sftp_realpath(
    sftps: State<'_, Sftps>,
    id: u32,
    path: String,
) -> Result<String, FsError> {
    let s = sftps.get(id)?;
    on_ssh(async move {
        s.realpath(&path_from_ui(&path))
            .await
            .map(|p| path_to_ui(&p))
    })
    .await
}

#[tauri::command]
pub async fn sftp_rename(
    sftps: State<'_, Sftps>,
    id: u32,
    from: String,
    to: String,
) -> Result<(), FsError> {
    let s = sftps.get(id)?;
    on_ssh(async move {
        s.rename(&path_from_ui(&from), &path_from_ui(&to), false)
            .await
    })
    .await
}

#[tauri::command]
pub async fn sftp_mkdir(sftps: State<'_, Sftps>, id: u32, path: String) -> Result<(), FsError> {
    let s = sftps.get(id)?;
    on_ssh(async move { s.mkdir(&path_from_ui(&path)).await }).await
}

#[tauri::command]
pub async fn sftp_chmod(
    sftps: State<'_, Sftps>,
    id: u32,
    path: String,
    mode: u32,
) -> Result<(), FsError> {
    let s = sftps.get(id)?;
    on_ssh(async move { s.chmod(&path_from_ui(&path), mode).await }).await
}

/// A file, a link, or an empty folder.
#[tauri::command]
pub async fn sftp_remove(
    sftps: State<'_, Sftps>,
    id: u32,
    path: String,
    dir: bool,
) -> Result<(), FsError> {
    let s = sftps.get(id)?;
    on_ssh(async move {
        let p = path_from_ui(&path);
        if dir {
            s.remove_dir(&p).await
        } else {
            s.remove_file(&p).await
        }
    })
    .await
}

/// Entries under a folder, for the delete question; `None` when there are over 10,000.
#[tauri::command]
pub async fn sftp_count(
    sftps: State<'_, Sftps>,
    id: u32,
    path: String,
) -> Result<Option<u64>, FsError> {
    let s = sftps.get(id)?;
    on_ssh(async move { sftp::count(&*s, &path_from_ui(&path), 10_000).await }).await
}

/// A folder and everything in it. Returns what could not be removed.
#[tauri::command]
pub async fn sftp_remove_tree(
    sftps: State<'_, Sftps>,
    id: u32,
    path: String,
) -> Result<Vec<FsError>, FsError> {
    let s = sftps.get(id)?;
    on_ssh(async move { Ok(sftp::remove_tree(&*s, &path_from_ui(&path)).await) }).await
}
