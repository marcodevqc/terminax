//! Serial Sessions (M7-01): open a Serial Profile's port, send a Break, change what Enter sends.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use tauri::State;
use tauri::ipc::{Channel, InvokeResponseBody};
use terminax_core::flow::Flow;
use terminax_core::profile::Protocol;
use terminax_core::serial::{self, LineEnding, PortInfo, SerialSession};

use crate::Sessions;
use crate::vault_cmd::VaultState;

#[tauri::command]
pub fn serial_ports() -> Vec<PortInfo> {
    serial::ports()
}

/// Opens Serial Profile `profile_id`. A Burner Session is never logged.
#[tauri::command]
pub async fn serial_open(
    sessions: State<'_, Sessions>,
    vault: State<'_, VaultState>,
    profile_id: String,
    burner: bool,
    on_event: Channel<InvokeResponseBody>,
) -> Result<u32, String> {
    let spec = {
        let open = vault.open.lock().unwrap();
        let store = &open.as_ref().ok_or("Unlock the Vault to connect")?.store;
        let p = store
            .profiles
            .iter()
            .find(|p| p.id == profile_id)
            .ok_or("This Profile is no longer in the Vault")?;
        if p.protocol != Protocol::Serial {
            return Err("Not a Serial Profile".into());
        }
        p.serial
            .clone()
            .ok_or("This Profile has no serial settings")?
    };
    let log = (!burner).then(crate::LogSlot::default);
    let events = crate::output(on_event, log.clone());
    // Opening can wait on a driver: off the async runtime's threads.
    let session = tauri::async_runtime::spawn_blocking(move || {
        SerialSession::open(&spec, Arc::new(Flow::default()), events)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    let id = sessions.next.fetch_add(1, Ordering::Relaxed) + 1;
    sessions.live.lock().unwrap().insert(id, Box::new(session));
    if burner {
        sessions.burner.lock().unwrap().insert(id);
    }
    if let Some(log) = log {
        sessions.logs.lock().unwrap().insert(id, log);
    }
    if !burner {
        let _ = crate::vault_cmd::remember_connection(&vault, &profile_id);
    }
    Ok(id)
}

#[tauri::command]
pub fn serial_break(sessions: State<'_, Sessions>, id: u32) -> Result<(), String> {
    // Returns as the break starts (serial.rs): the Sessions lock is not held for its 250 ms.
    let live = sessions.live.lock().unwrap();
    let s = live.get(&id).ok_or("That Session has ended")?;
    s.send_break().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn serial_line_ending(
    sessions: State<'_, Sessions>,
    id: u32,
    enter: LineEnding,
) -> Result<(), String> {
    let mut live = sessions.live.lock().unwrap();
    live.get_mut(&id)
        .ok_or("That Session has ended")?
        .set_line_ending(enter);
    Ok(())
}
