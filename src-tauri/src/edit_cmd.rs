//! Edit a remote file in a local editor (M6-05). The file comes down through the Transfer
//! Queue into a private folder, opens in the user's editor, and each save goes back up through
//! the queue, after checking the server's copy did not change meanwhile. Closing the File
//! Session, or the app, deletes the copy.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{AppHandle, Manager, State};
use tauri_plugin_opener::OpenerExt;
use terminax_core::edit::{EditDir, Stamp, Watch};
use terminax_core::remote::Remote;
use terminax_core::sftp::{FileSession, Kind, path_from_ui};
use terminax_core::transfer::{Direction, Request, Resolve, State as TState, local_name};
use tokio::sync::oneshot;

use crate::sftp_cmd::Sftps;
use crate::transfer_cmd::Transfers;

const POLL: Duration = Duration::from_secs(1);

#[derive(Default)]
pub struct Edits {
    /// Made on first use; dropped (deleting every copy) when the app exits.
    dir: Mutex<Option<EditDir>>,
    copies: Mutex<HashMap<u64, Copy>>,
    next: AtomicU64,
    sink: Arc<Mutex<Option<Channel<InvokeResponseBody>>>>,
}

struct Copy {
    sftp: u32,
    task: tauri::async_runtime::JoinHandle<()>,
    /// Waiting for "overwrite the server's changed file?".
    answer: Option<oneshot::Sender<bool>>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
enum Step {
    Opening,
    Editing,
    Saving,
    /// Unix milliseconds.
    Saved {
        at: u64,
    },
    /// The server's file changed since it was opened or last saved: overwrite it?
    Changed,
    Failed {
        reason: String,
    },
    Closed,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Ev<'a> {
    id: u64,
    pane: &'a str,
    name: &'a str,
    #[serde(flatten)]
    step: Step,
}

impl Edits {
    /// Delete copy `id` and stop watching it.
    fn close(&self, id: u64) {
        if let Some(c) = self.copies.lock().unwrap().remove(&id) {
            c.task.abort();
        }
        if let Some(d) = self.dir.lock().unwrap().as_ref() {
            d.remove(id);
        }
    }

    /// The File Session `sftp` closed: its copies go with it.
    pub fn close_sftp(&self, sftp: u32) {
        let ids: Vec<u64> = self
            .copies
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, c)| c.sftp == sftp)
            .map(|(id, _)| *id)
            .collect();
        ids.into_iter().for_each(|id| self.close(id));
    }

    /// The app is exiting: every copy is deleted.
    pub fn wipe(&self) {
        for (_, c) in self.copies.lock().unwrap().drain() {
            c.task.abort();
        }
        self.dir.lock().unwrap().take();
    }

    fn make(&self, app: &AppHandle, id: u64) -> Result<PathBuf, String> {
        let mut dir = self.dir.lock().unwrap();
        if dir.is_none() {
            *dir = Some(EditDir::new(edit_root(app)?).map_err(|e| e.to_string())?);
        }
        dir.as_ref().unwrap().make(id).map_err(|e| e.to_string())
    }
}

/// `$XDG_RUNTIME_DIR` when there is one (memory, private to the user), else the app's cache.
/// One folder per process; what crashed runs left is cleared at the next start (Linux).
fn edit_root(app: &AppHandle) -> Result<PathBuf, String> {
    let base = match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(r) if Path::new(&r).is_absolute() => PathBuf::from(r).join("terminax-edit"),
        _ => app
            .path()
            .app_cache_dir()
            .map_err(|e| e.to_string())?
            .join("edit"),
    };
    #[cfg(target_os = "linux")]
    if let Ok(rd) = std::fs::read_dir(&base) {
        for e in rd.flatten() {
            let pid = e.file_name().to_str().and_then(|n| n.parse::<u32>().ok());
            if pid.is_some_and(|p| !Path::new(&format!("/proc/{p}")).exists()) {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
    Ok(base.join(std::process::id().to_string()))
}

#[tauri::command]
pub fn edit_subscribe(edits: State<'_, Edits>, on_event: Channel<InvokeResponseBody>) {
    *edits.sink.lock().unwrap() = Some(on_event);
}

/// The folder a remote path is in (`/` for one at the top).
fn parent(p: &[u8]) -> Vec<u8> {
    match p.iter().rposition(|&c| c == b'/') {
        Some(0) | None => b"/".to_vec(),
        Some(i) => p[..i].to_vec(),
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Open remote file `remote` of Pane `pane` (File Session `sftp_id`) in `editor` (empty: the
/// system's default). Returns the copy's id; progress comes on `edit_subscribe`.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn edit_open(
    app: AppHandle,
    pane: String,
    sftp_id: u32,
    session: String,
    profile: Option<String>,
    remote: String,
    editor: String,
    editor_args: Vec<String>,
) -> Result<u64, String> {
    let edits = app.state::<Edits>();
    let transfers = app.state::<Transfers>();
    let fs = app
        .state::<Sftps>()
        .live
        .lock()
        .unwrap()
        .get(&sftp_id)
        .map(|(_, s, _)| s.clone())
        .ok_or("The File Session of that Pane has ended")?;
    if !transfers.queue.attached(&pane) {
        return Err("Open the File Panel of that Pane first".into());
    }
    let path = path_from_ui(&remote);
    let base_name = path[path.iter().rposition(|&c| c == b'/').map_or(0, |i| i + 1)..].to_vec();
    let base_name = base_name.as_slice();
    let name = String::from_utf8_lossy(base_name).into_owned();
    // The save goes back under the copy's name: it must be the server's name exactly.
    if base_name.is_empty() || local_name(base_name).to_str() != Some(name.as_str()) {
        return Err(format!(
            "“{name}” cannot be a file name on this computer; rename it on the server to edit it"
        ));
    }
    let entry = stat(&fs, &path).await?;
    if entry.kind != Kind::File {
        return Err(format!("“{name}” is not a file"));
    }
    let id = edits.next.fetch_add(1, Ordering::Relaxed) + 1;
    let dir = edits.make(&app, id)?;
    let job = Job {
        app: app.clone(),
        id,
        pane,
        name,
        session,
        profile,
        fs,
        remote: path,
        local: dir.join(base_name_os(base_name)),
        dir,
        base: Stamp::from(&entry),
        editor,
        editor_args,
    };
    // Registered before the task starts, so the task never runs unrecorded.
    let mut copies = edits.copies.lock().unwrap();
    let task = tauri::async_runtime::spawn(job.run());
    copies.insert(
        id,
        Copy {
            sftp: sftp_id,
            task,
            answer: None,
        },
    );
    Ok(id)
}

#[cfg(unix)]
fn base_name_os(b: &[u8]) -> std::ffi::OsString {
    <std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(b).to_os_string()
}
#[cfg(not(unix))]
fn base_name_os(b: &[u8]) -> std::ffi::OsString {
    String::from_utf8_lossy(b).into_owned().into()
}

async fn stat(fs: &Arc<Remote>, path: &[u8]) -> Result<terminax_core::sftp::Entry, String> {
    let (fs, path) = (fs.clone(), path.to_vec());
    terminax_core::ssh::runtime()
        .spawn(async move { fs.stat(&path, true).await })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

/// The answer to `Step::Changed`.
#[tauri::command]
pub fn edit_answer(edits: State<'_, Edits>, id: u64, overwrite: bool) {
    if let Some(tx) = edits
        .copies
        .lock()
        .unwrap()
        .get_mut(&id)
        .and_then(|c| c.answer.take())
    {
        let _ = tx.send(overwrite);
    }
}

/// Stop editing: the copy is deleted (the editor may still show it, unsaved).
#[tauri::command]
pub fn edit_stop(edits: State<'_, Edits>, id: u64) {
    edits.close(id);
}

struct Job {
    app: AppHandle,
    id: u64,
    pane: String,
    name: String,
    session: String,
    profile: Option<String>,
    fs: Arc<Remote>,
    remote: Vec<u8>,
    dir: PathBuf,
    local: PathBuf,
    base: Stamp,
    editor: String,
    editor_args: Vec<String>,
}

impl Job {
    fn emit(&self, step: Step) {
        let edits = self.app.state::<Edits>();
        if let Some(ch) = edits.sink.lock().unwrap().as_ref() {
            let ev = Ev {
                id: self.id,
                pane: &self.pane,
                name: &self.name,
                step,
            };
            if let Ok(json) = serde_json::to_string(&ev) {
                let _ = ch.send(InvokeResponseBody::Json(json));
            }
        }
    }

    /// Queue a Transfer and wait for its end.
    async fn transfer(&self, direction: Direction) -> Result<(), String> {
        let transfers = self.app.state::<Transfers>();
        let (remote, local) = match direction {
            Direction::Download => (self.remote.clone(), self.dir.clone()),
            Direction::Upload => (parent(&self.remote), self.local.clone()),
        };
        let r = Request {
            group: self.pane.clone(),
            session: self.session.clone(),
            profile: self.profile.clone(),
            direction,
            remote,
            local,
        };
        let policy = (direction == Direction::Upload).then_some(Resolve::Overwrite);
        let tid = transfers.queue.add_with(r, policy);
        let ended = transfers.ended(tid);
        // It may have ended before `ended` was registered.
        let state = match transfers.queue.get(tid).map(|t| t.state) {
            Some(s @ (TState::Done | TState::Failed { .. } | TState::Cancelled)) => s,
            _ => ended.await.unwrap_or(TState::Cancelled),
        };
        match state {
            TState::Done => Ok(()),
            TState::Failed { reason } => Err(reason),
            _ => Err("The transfer was cancelled".into()),
        }
    }

    async fn run(self) {
        self.emit(Step::Opening);
        let opened = async {
            self.transfer(Direction::Download).await?;
            self.launch()?;
            Watch::new(self.local.clone()).map_err(|e| e.to_string())
        };
        match opened.await {
            Ok(watch) => self.watch(watch).await,
            Err(reason) => {
                self.emit(Step::Failed { reason });
                // Nothing to edit: the copy (if any) goes now.
                self.app.state::<Edits>().close(self.id);
            }
        }
    }

    async fn watch(&self, mut watch: Watch) {
        self.emit(Step::Editing);
        let mut base = self.base;
        loop {
            tokio::time::sleep(POLL).await;
            let bytes = match watch.poll() {
                Ok(Some(b)) => b,
                Ok(None) => continue,
                Err(e) => {
                    self.emit(Step::Failed {
                        reason: e.to_string(),
                    });
                    continue;
                }
            };
            match stat(&self.fs, &self.remote).await {
                Ok(e) if Stamp::from(&e) == base => {}
                Ok(_) => {
                    if !self.ask().await {
                        continue;
                    }
                }
                // Gone or unreachable: the upload says which.
                Err(_) => {}
            }
            self.emit(Step::Saving);
            match self.transfer(Direction::Upload).await {
                Ok(()) => {
                    watch.uploaded(&bytes);
                    if let Ok(e) = stat(&self.fs, &self.remote).await {
                        base = Stamp::from(&e);
                    }
                    self.emit(Step::Saved { at: now_ms() });
                }
                Err(reason) => self.emit(Step::Failed { reason }),
            }
        }
    }

    /// Ask whether to overwrite the server's changed file; no answer (closed) is no.
    async fn ask(&self) -> bool {
        let (tx, rx) = oneshot::channel();
        let edits = self.app.state::<Edits>();
        match edits.copies.lock().unwrap().get_mut(&self.id) {
            Some(c) => c.answer = Some(tx),
            None => return false,
        }
        self.emit(Step::Changed);
        rx.await.unwrap_or(false)
    }

    fn launch(&self) -> Result<(), String> {
        let program = self.editor.trim();
        if program.is_empty() {
            return self
                .app
                .opener()
                .open_path(self.local.to_string_lossy(), None::<&str>)
                .map_err(|e| format!("No program opens this kind of file: {e}"));
        }
        let mut child = std::process::Command::new(program)
            .args(&self.editor_args)
            .arg(&self.local)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|e| format!("Could not start {program}: {e}"))?;
        // Reaped when it exits; the copy is watched either way (many editors hand off and quit).
        std::thread::spawn(move || drop(child.wait()));
        Ok(())
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // Aborted (closed) or finished: say so, so the Pane stops showing it.
        self.emit(Step::Closed);
    }
}

#[cfg(test)]
mod tests {
    use super::parent;

    #[test]
    fn saves_go_into_the_folder_the_file_came_from() {
        assert_eq!(parent(b"/etc/nginx/nginx.conf"), b"/etc/nginx");
        assert_eq!(parent(b"/motd"), b"/");
        assert_eq!(parent(b"relative.txt"), b"/");
    }
}
