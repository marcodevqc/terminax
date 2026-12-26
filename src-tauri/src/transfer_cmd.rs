//! The Transfer Queue for the UI. Changes go out in one batch every 100 ms, however many
//! Transfers moved, so a long queue never floods the UI. Unfinished Transfers are kept in the
//! Vault when the app closes, never in a plain file.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;
use tauri::State;
use tauri::ipc::{Channel, InvokeResponseBody};
use terminax_core::remote::Remote;
use terminax_core::sftp::path_from_ui;
use terminax_core::transfer::{
    Direction, Event, Queue, Request, Resolve, State as TState, Transfer, View,
};

use crate::Sessions;
use crate::sftp_cmd::Sftps;
use crate::vault_cmd::{VaultState, edit_vault};

type Sink = Arc<Mutex<Option<Channel<InvokeResponseBody>>>>;

#[derive(Default)]
struct Pending {
    changed: HashMap<u64, View>,
    removed: Vec<u64>,
}

pub struct Transfers {
    pub(crate) queue: Queue<Remote>,
    /// Told when a Transfer ends (done, failed or cancelled): editing waits on its own.
    ends: Ends,
    sink: Sink,
    /// Panes whose File Session belongs to a Burner Session: their Transfers are never kept.
    burner: Mutex<std::collections::HashSet<String>>,
}

impl Transfers {
    pub fn cancel_profile(&self, id: &str) {
        self.queue.cancel_profile(id);
    }

    pub fn detach_fs(&self, fs: &Arc<Remote>) {
        self.queue.detach_fs(fs);
    }
}

type Ends = Arc<Mutex<HashMap<u64, tokio::sync::oneshot::Sender<TState>>>>;

impl Transfers {
    /// The state Transfer `id` ends in; an error if it is removed first. Call it right after
    /// adding the Transfer, before it can end.
    pub fn ended(&self, id: u64) -> tokio::sync::oneshot::Receiver<TState> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.ends.lock().unwrap().insert(id, tx);
        rx
    }
}

impl Default for Transfers {
    fn default() -> Self {
        let pending = Arc::new(Mutex::new(Pending::default()));
        let p = pending.clone();
        let ends: Ends = Arc::default();
        let e2 = ends.clone();
        let queue = Queue::new(move |e| {
            if let Event::Changed(v) = &e
                && matches!(
                    v.state,
                    TState::Done | TState::Failed { .. } | TState::Cancelled
                )
                && let Some(tx) = e2.lock().unwrap().remove(&v.id)
            {
                let _ = tx.send(v.state.clone());
            }
            let mut p = p.lock().unwrap();
            match e {
                Event::Changed(v) => {
                    p.changed.insert(v.id, v);
                }
                Event::Removed { ids } => {
                    ids.iter().for_each(|id| drop(p.changed.remove(id)));
                    p.removed.extend(ids);
                }
            }
        });
        let sink: Sink = Arc::default();
        let out = sink.clone();
        std::thread::Builder::new()
            .name("terminax-transfer-events".into())
            .spawn(move || {
                // shortcut: wakes every 100 ms even when idle; a condvar would sleep instead.
                loop {
                    std::thread::sleep(Duration::from_millis(100));
                    let (changed, removed) = {
                        let mut p = pending.lock().unwrap();
                        if p.changed.is_empty() && p.removed.is_empty() {
                            continue;
                        }
                        let changed: Vec<View> = p.changed.drain().map(|(_, v)| v).collect();
                        (changed, std::mem::take(&mut p.removed))
                    };
                    if let Some(ch) = out.lock().unwrap().as_ref() {
                        let msg = serde_json::json!({ "changed": changed, "removed": removed });
                        let _ = ch.send(InvokeResponseBody::Json(msg.to_string()));
                    }
                }
            })
            .expect("transfer event thread");
        Transfers {
            queue,
            ends,
            sink,
            burner: Mutex::default(),
        }
    }
}

/// Receive batches of changes from now on; returns every Transfer as it stands.
#[tauri::command]
pub fn transfer_subscribe(
    t: State<'_, Transfers>,
    on_event: Channel<InvokeResponseBody>,
) -> Vec<View> {
    *t.sink.lock().unwrap() = Some(on_event);
    t.queue.list()
}

/// The Pane `pane` has SFTP Session `sftp_id`: its Transfers run on it, waiting ones resume.
#[tauri::command]
pub fn transfer_attach(
    t: State<'_, Transfers>,
    sftps: State<'_, Sftps>,
    sessions: State<'_, crate::Sessions>,
    pane: String,
    sftp_id: u32,
) -> Result<(), String> {
    let (ssh, s, dest) = sftps
        .live
        .lock()
        .unwrap()
        .get(&sftp_id)
        .map(|(ssh, s, d)| (*ssh, s.clone(), d.clone()))
        .ok_or("The SFTP Session of that Pane has ended")?;
    // An FTP File Session (no SSH Session) is marked Burner by its own id.
    let owner = if ssh == 0 { sftp_id } else { ssh };
    if sessions.burner.lock().unwrap().contains(&owner) {
        t.burner.lock().unwrap().insert(pane.clone());
    }
    t.queue.attach(&pane, s, &dest);
    Ok(())
}

#[tauri::command]
pub fn transfer_set_limit(t: State<'_, Transfers>, n: usize) {
    t.queue.set_limit(n);
}

/// Queue a Transfer. Download: `remote` is the file or folder, `local` the folder it goes
/// into. Upload: `local` is the file or folder, `remote` the folder it goes into.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub fn transfer_add(
    t: State<'_, Transfers>,
    pane: String,
    session: String,
    profile: Option<String>,
    direction: Direction,
    remote: String,
    local: String,
) -> Result<u64, String> {
    let local = PathBuf::from(local);
    // The UI passes paths from native dialogs and drops; check them anyway.
    if !local.is_absolute() {
        return Err("Choose a folder on this computer".into());
    }
    match direction {
        Direction::Download if !local.is_dir() => {
            return Err(format!("{} is not a folder", local.display()));
        }
        Direction::Upload if !local.exists() => {
            return Err(format!("{} does not exist", local.display()));
        }
        _ => {}
    }
    if !t.queue.attached(&pane) {
        return Err("Open the File Panel of that Pane first".into());
    }
    Ok(t.queue.add(Request {
        group: pane,
        session,
        profile,
        direction,
        remote: path_from_ui(&remote),
        local,
    }))
}

#[tauri::command]
pub fn transfer_pause(t: State<'_, Transfers>, id: u64) {
    t.queue.pause(id);
}

#[tauri::command]
pub fn transfer_resume(t: State<'_, Transfers>, id: u64) {
    t.queue.resume(id);
}

#[tauri::command]
pub fn transfer_cancel(t: State<'_, Transfers>, id: u64) {
    t.queue.cancel(id);
}

#[tauri::command]
pub fn transfer_answer(t: State<'_, Transfers>, id: u64, resolve: Resolve, all: bool) {
    t.queue.answer(id, resolve, all);
}

#[tauri::command]
pub fn transfer_clear(t: State<'_, Transfers>) {
    t.queue.clear_finished();
}

#[derive(Serialize)]
pub struct FileRow {
    name: String,
    done: u64,
    size: u64,
    finished: bool,
}

/// The files of a folder Transfer.
#[tauri::command]
pub fn transfer_items(t: State<'_, Transfers>, id: u64) -> Vec<FileRow> {
    t.queue
        .items(id)
        .into_iter()
        .map(|(name, done, size, finished)| FileRow {
            name,
            done,
            size,
            finished,
        })
        .collect()
}

/// Pause everything and keep what is unfinished in the Vault, for the next start.
#[tauri::command]
pub async fn transfers_keep(
    t: State<'_, Transfers>,
    vault: State<'_, VaultState>,
) -> Result<usize, String> {
    t.queue.pause_all();
    // Give running Transfers a moment to stop and note how far they got.
    // shortcut: waits at most 2 s, then keeps what it has (a resume re-checks the part file
    // anyway); wait on the Transfers themselves if quitting ever loses progress.
    for _ in 0..40 {
        if !t.queue.list().iter().any(|v| v.state == TState::Running) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let unfinished = keepable(t.queue.unfinished(), &t.burner.lock().unwrap());
    let n = unfinished.len();
    if n > 0 {
        edit_vault(&vault, |e| {
            e.transfers.extend(unfinished);
            Ok(())
        })?;
    }
    Ok(n)
}

/// The unfinished Transfers to keep for resuming: none of a Burner Session's (ADR 0015).
fn keepable(
    unfinished: Vec<terminax_core::transfer::Transfer>,
    burner: &std::collections::HashSet<String>,
) -> Vec<terminax_core::transfer::Transfer> {
    unfinished
        .into_iter()
        .filter(|x| !burner.contains(&x.group))
        .collect()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Kept {
    profile: Option<String>,
    session: String,
    name: String,
    direction: Direction,
    done: u64,
    total: u64,
}

/// The server SSH Session `session_id` reaches, as the backend recorded it at login.
fn dest_of(sessions: &Sessions, session_id: u32) -> Result<String, String> {
    sessions
        .links
        .lock()
        .unwrap()
        .get(&session_id)
        .map(|(_, d)| d.clone())
        .ok_or_else(|| "That Session has ended".into())
}

/// Transfers kept from an earlier run that were made on the server Session `session_id`
/// reaches.
#[tauri::command]
pub fn transfers_kept(
    vault: State<'_, VaultState>,
    sessions: State<'_, Sessions>,
    session_id: u32,
) -> Result<Vec<Kept>, String> {
    let dest = dest_of(&sessions, session_id)?;
    let open = vault.open.lock().unwrap();
    let Some(v) = open.as_ref() else {
        return Ok(Vec::new());
    };
    Ok(v.store
        .transfers
        .iter()
        .filter(|t| t.dest == dest)
        .map(|t| {
            let (done, total) = t.totals();
            Kept {
                profile: t.profile.clone(),
                session: t.session.clone(),
                name: t.top_name(),
                direction: t.direction,
                done,
                total,
            }
        })
        .collect())
}

/// Take the kept Transfers made on the server Session `session_id` reaches out of the Vault.
fn take_kept(
    vault: &VaultState,
    sessions: &Sessions,
    session_id: u32,
) -> Result<Vec<Transfer>, String> {
    let dest = dest_of(sessions, session_id)?;
    edit_vault(vault, |e| {
        let (mine, rest) = std::mem::take(e.transfers)
            .into_iter()
            .partition(|x| x.dest == dest);
        *e.transfers = rest;
        Ok::<Vec<_>, String>(mine)
    })
}

/// Put those kept Transfers back in the queue, carried by Pane `pane`. They wait until it
/// attaches a File Session to the same server.
#[tauri::command]
pub fn transfers_restore(
    t: State<'_, Transfers>,
    vault: State<'_, VaultState>,
    sessions: State<'_, Sessions>,
    session_id: u32,
    pane: String,
) -> Result<usize, String> {
    let taken = take_kept(&vault, &sessions, session_id)?;
    let n = taken.len();
    t.queue.restore(taken, &pane);
    Ok(n)
}

/// Drop those kept Transfers (the user chose not to resume them).
#[tauri::command]
pub fn transfers_forget(
    vault: State<'_, VaultState>,
    sessions: State<'_, Sessions>,
    session_id: u32,
) -> Result<(), String> {
    take_kept(&vault, &sessions, session_id).map(drop)
}

#[tauri::command]
pub fn transfer_retry(t: State<'_, Transfers>, id: u64) {
    t.queue.retry(id);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_burner_panes_transfers_are_not_kept() {
        let t = |group: &str| {
            serde_json::from_value::<terminax_core::transfer::Transfer>(serde_json::json!({
                "id": 1, "group": group, "session": "s", "profile": null, "direction": "download",
                "remote": "/f", "local": "/tmp", "state": {"kind": "paused"}, "items": [], "scanned": false,
                "policy": null, "note": null,
            }))
            .unwrap()
        };
        let burner = std::collections::HashSet::from(["b".to_string()]);
        let kept = keepable(vec![t("a"), t("b")], &burner);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].group, "a");
    }
}
