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
use terminax_core::sftp::{SftpSession, path_from_ui};
use terminax_core::transfer::{Direction, Event, Queue, Request, Resolve, State as TState, View};

use crate::sftp_cmd::Sftps;
use crate::vault_cmd::{VaultState, edit_vault};

type Sink = Arc<Mutex<Option<Channel<InvokeResponseBody>>>>;

#[derive(Default)]
struct Pending {
    changed: HashMap<u64, View>,
    removed: Vec<u64>,
}

pub struct Transfers {
    queue: Queue<SftpSession>,
    sink: Sink,
}

impl Default for Transfers {
    fn default() -> Self {
        let pending = Arc::new(Mutex::new(Pending::default()));
        let p = pending.clone();
        let queue = Queue::new(move |e| {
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
        Transfers { queue, sink }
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
    pane: String,
    sftp_id: u32,
) -> Result<(), String> {
    let s = sftps
        .live
        .lock()
        .unwrap()
        .get(&sftp_id)
        .map(|(_, s)| s.clone())
        .ok_or("That file session has ended")?;
    t.queue.attach(&pane, s);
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
    for _ in 0..40 {
        if !t.queue.list().iter().any(|v| v.state == TState::Running) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let unfinished = t.queue.unfinished();
    let n = unfinished.len();
    if n > 0 {
        edit_vault(&vault, |e| {
            e.transfers.extend(unfinished);
            Ok(())
        })?;
    }
    Ok(n)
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

/// Transfers kept from an earlier run.
#[tauri::command]
pub fn transfers_kept(vault: State<'_, VaultState>) -> Vec<Kept> {
    let open = vault.open.lock().unwrap();
    let Some(v) = open.as_ref() else {
        return Vec::new();
    };
    v.store
        .transfers
        .iter()
        .map(|t| {
            let (done, total) = t
                .items
                .iter()
                .filter(|i| !i.dir)
                .fold((0, 0), |(d, s), i| (d + i.done, s + i.size));
            Kept {
                profile: t.profile.clone(),
                session: t.session.clone(),
                name: match t.direction {
                    Direction::Download => {
                        terminax_core::sftp::display(terminax_core::sftp::basename(&t.remote))
                    }
                    Direction::Upload => t
                        .local
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                },
                direction: t.direction,
                done,
                total,
            }
        })
        .collect()
}

/// Put the kept Transfers of `profile` back in the queue, carried by Pane `pane`. They wait
/// until it attaches a file session.
#[tauri::command]
pub fn transfers_restore(
    t: State<'_, Transfers>,
    vault: State<'_, VaultState>,
    profile: String,
    pane: String,
) -> Result<usize, String> {
    let taken = edit_vault(&vault, |e| {
        let (mine, rest) = std::mem::take(e.transfers)
            .into_iter()
            .partition(|x| x.profile.as_deref() == Some(profile.as_str()));
        *e.transfers = rest;
        Ok::<Vec<_>, String>(mine)
    })?;
    let n = taken.len();
    t.queue.restore(taken, &pane);
    Ok(n)
}

/// Drop every kept Transfer (the user chose not to resume).
#[tauri::command]
pub fn transfers_forget(vault: State<'_, VaultState>) -> Result<(), String> {
    edit_vault(&vault, |e| {
        e.transfers.clear();
        Ok(())
    })
}

#[tauri::command]
pub fn transfer_retry(t: State<'_, Transfers>, id: u64) {
    t.queue.retry(id);
}
