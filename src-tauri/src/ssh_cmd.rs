//! SSH commands. The UI names a Profile by id; host, port, user and Known Host come from the
//! Vault, never from the UI.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use tauri::State;
use tauri::ipc::{Channel, InvokeResponseBody};
use terminax_core::flow::Flow;
use terminax_core::profile::Login;
use terminax_core::session::{Event, Size};
use terminax_core::ssh::{self, Failure, KnownHost, Options, Target};
use zeroize::Zeroizing;

use crate::Sessions;
use crate::vault_cmd::{VaultState, edit_field, password_key, save_secret};

/// Host keys shown in a "Trust this host?" prompt, by host, port and fingerprint. Trusting
/// stores exactly the key the server presented with the fingerprint the user saw, never a key
/// the UI supplies, and a later connection presenting another key cannot take its place.
#[derive(Default)]
pub struct PendingKeys(Mutex<HashMap<String, String>>);

fn pending_key(host: &str, port: u16, fingerprint: &str) -> String {
    format!("{host}:{port} {fingerprint}")
}

fn other(reason: impl Into<String>) -> Failure {
    Failure::Other {
        reason: reason.into(),
    }
}

#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn ssh_open(
    sessions: State<'_, Sessions>,
    vault: State<'_, VaultState>,
    pending: State<'_, PendingKeys>,
    profile_id: String,
    cols: u16,
    rows: u16,
    password: Option<String>,
    save_password: bool,
    on_event: Channel<InvokeResponseBody>,
) -> Result<u32, Failure> {
    let typed = password.map(Zeroizing::new);
    let (profile, known, saved) = {
        let open = vault.open.lock().unwrap();
        let v = open
            .as_ref()
            .ok_or_else(|| other("Unlock the Vault to connect"))?;
        let p = v
            .store
            .profiles
            .iter()
            .find(|p| p.id == profile_id)
            .cloned()
            .ok_or_else(|| other("This Profile no longer exists"))?;
        let known = v
            .store
            .known_hosts
            .iter()
            .find(|k| k.host == p.host && k.port == p.port)
            .cloned();
        let saved = v
            .store
            .secrets
            .get(&password_key(&p.id))
            .map(|s| Zeroizing::new(s.clone()));
        (p, known, saved)
    };
    if profile.login != Login::Password {
        return Err(other(
            "Key, agent and keyboard-interactive logins are not available in this build yet",
        ));
    }
    if profile.jump.is_some() {
        return Err(other(
            "Jump Hosts are not available in this build yet; clear it in the Profile to connect directly",
        ));
    }

    let to_save = if save_password { typed.clone() } else { None };
    let opts = Options {
        target: Target {
            host: profile.host.clone(),
            port: profile.port,
            user: profile.user.clone(),
        },
        known,
        password: typed.or(saved),
        size: Size { cols, rows },
        flow: Arc::new(Flow::default()),
    };
    let status_ch = on_event.clone();
    let status = move |s: &str| {
        let _ = status_ch.send(InvokeResponseBody::Json(
            serde_json::json!({ "status": s }).to_string(),
        ));
    };
    let events = move |e| {
        let _ = match e {
            Event::Data(d) => on_event.send(InvokeResponseBody::Raw(d)),
            Event::Exit(code) => on_event.send(InvokeResponseBody::Json(
                serde_json::json!({ "exit": code }).to_string(),
            )),
        };
    };
    let result = ssh::runtime()
        .spawn(ssh::connect(opts, status, events))
        .await
        .map_err(|e| other(e.to_string()))?;

    let session = match result {
        Ok(s) => s,
        Err(f) => {
            if let Failure::UnknownHost {
                key, fingerprint, ..
            } = &f
            {
                pending.0.lock().unwrap().insert(
                    pending_key(&profile.host, profile.port, fingerprint),
                    key.clone(),
                );
            }
            return Err(f);
        }
    };
    if let Some(pw) = to_save {
        // The Session is up either way; a failed save only means being asked next time.
        // Only if the Profile still points where this password was just accepted.
        let p = &profile;
        let _ = save_secret(&vault, password_key(&p.id), &pw, |store| {
            store
                .profiles
                .iter()
                .any(|q| q.id == p.id && q.host == p.host && q.port == p.port && q.user == p.user)
        });
    }
    let id = sessions.next.fetch_add(1, Ordering::Relaxed) + 1;
    sessions.live.lock().unwrap().insert(id, Box::new(session));
    Ok(id)
}

/// Trust the key last presented by `host:port`. A host that already has a Known Host keeps
/// it: a changed key is never replaced from here.
#[tauri::command]
pub fn known_host_trust(
    vault: State<'_, VaultState>,
    pending: State<'_, PendingKeys>,
    host: String,
    port: u16,
    fingerprint: String,
) -> Result<(), String> {
    let key = pending
        .0
        .lock()
        .unwrap()
        .remove(&pending_key(&host, port, &fingerprint))
        .ok_or("The host presented a different key; connect again")?;
    edit_field(
        &vault,
        |s| &mut s.known_hosts,
        |all| {
            if all.iter().any(|k| k.host == host && k.port == port) {
                return Err("This host already has a different trusted key".into());
            }
            all.push(KnownHost { host, port, key });
            Ok(())
        },
    )
}
