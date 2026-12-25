//! RDP and VNC Sessions (M7-05, M7-07): a remote desktop on the Pane's canvas. As for SSH, the
//! Profile's host, user, trusted certificate, Jump Hosts and saved passwords come from the
//! Vault; the UI only names the Profile. Pixels go to the Pane as raw messages, an 8-byte
//! header (x, y, w, h, little-endian u16) and RGBA rows; everything else as JSON.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use serde::Serialize;
use tauri::State;
use tauri::ipc::{Channel, InvokeResponseBody};
use terminax_core::desktop::{Desktop, Input};
use terminax_core::net::Via;
use terminax_core::profile::{self, Protocol};
use terminax_core::ssh::{self, Failure};
use terminax_core::vault::Store;
use terminax_core::vnc::Update;
use terminax_core::{rdp, vnc};
use zeroize::Zeroizing;

use crate::Sessions;
use crate::route::{self, OpenOpts, TorState};
use crate::ssh_cmd::{
    BurnerKeys, Forget, PendingKeys, Prompts, hops_of, load_hops, other, pending_key, reason,
    save_hops,
};
use crate::vault_cmd::{VaultState, password_key, remember_connection, save_secret};

#[derive(Serialize)]
pub struct DesktopOpened {
    id: u32,
    width: u16,
    height: u16,
    /// The desktop's name, as a VNC server gives it; empty for RDP.
    name: String,
}

fn json(ch: &Channel<InvokeResponseBody>, v: serde_json::Value) {
    let _ = ch.send(InvokeResponseBody::Json(v.to_string()));
}

/// Sends an [`Update`] to the Pane.
fn to_pane(ch: Channel<InvokeResponseBody>) -> impl Fn(Update) + Send + Sync + 'static {
    move |u| match u {
        Update::Frame { x, y, w, h, rgba } => {
            let mut b = Vec::with_capacity(8 + rgba.len());
            for v in [x, y, w, h] {
                b.extend_from_slice(&v.to_le_bytes());
            }
            b.extend_from_slice(&rgba);
            let _ = ch.send(InvokeResponseBody::Raw(b));
        }
        Update::Resize { w, h } => json(&ch, serde_json::json!({ "resize": { "w": w, "h": h } })),
        Update::Done => json(&ch, serde_json::json!({ "done": true })),
        Update::Bell => json(&ch, serde_json::json!({ "bell": true })),
        Update::Clipboard(text) => json(&ch, serde_json::json!({ "clipboard": text })),
        Update::End(why) => json(&ch, serde_json::json!({ "end": why })),
    }
}

/// Opens RDP or VNC Profile `profile_id` at the `host` and `port` the Pane named. VNC is not
/// encrypted: it opens once the plaintext warning for that address was accepted (`accept_plain`)
/// or turned off for the Profile, as for Telnet. `width` and `height` are the Pane's size.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn desktop_open(
    sessions: State<'_, Sessions>,
    vault: State<'_, VaultState>,
    pending: State<'_, PendingKeys>,
    prompts: State<'_, Prompts>,
    tor: State<'_, TorState>,
    burner_keys: State<'_, BurnerKeys>,
    profile_id: String,
    host: String,
    port: u16,
    accept_plain: bool,
    width: u16,
    height: u16,
    opts: Option<OpenOpts>,
    on_event: Channel<InvokeResponseBody>,
) -> Result<DesktopOpened, Failure> {
    let opts = opts.unwrap_or_default();
    let burner = opts.burner;
    let adhoc = match &opts.adhoc {
        Some(p) => opts.adhoc(p.protocol)?,
        None => None,
    };
    let profile_id = adhoc.as_ref().map_or(profile_id, |p| p.id.clone());
    // Everything comes from one look at the Vault, under its lock (see `Prompts::watch`).
    let (dest, saved, known, loaded, plan, (epoch, mut locked)) = {
        let open = vault.open.lock().unwrap();
        let store = &open
            .as_ref()
            .ok_or_else(|| other("Unlock the Vault to connect"))?
            .store;
        // A quick connect reads no secret: its passwords are asked for.
        let empty = Store::default();
        let secrets = if adhoc.is_some() { &empty } else { store };
        let all = adhoc.clone().map(|p| vec![p]);
        let all = all.as_deref().unwrap_or(&store.profiles);
        let chain = profile::chain(all, &profile_id).map_err(|e| other(reason(e)))?;
        let dest = chain[0];
        if !dest.protocol.is_desktop() {
            return Err(other("This Profile is not a remote desktop"));
        }
        if (dest.host.as_str(), dest.port) != (host.as_str(), port) {
            return Err(other(
                "This Profile changed: close the Tab and open it again",
            ));
        }
        if dest.protocol == Protocol::Vnc && !dest.plain_ok && !accept_plain {
            return Err(other("VNC is not encrypted: accept the warning to connect"));
        }
        // The route carries the first hop (ADR 0013), as for SSH.
        let first = match &dest.route {
            profile::Route::Direct => *chain.last().expect("a chain has its destination"),
            _ => dest,
        };
        let mut plan = route::plan(secrets, first, opts.tor_once);
        plan.isolation = dest.id.clone();
        let saved = secrets
            .secrets
            .get(&password_key(&dest.id))
            .map(|s| Zeroizing::new(s.clone()));
        let known = store
            .known_hosts
            .iter()
            .find(|k| k.host == dest.host && k.port == dest.port && k.is_tls())
            .cloned()
            .or_else(|| {
                burner
                    .then(|| burner_keys.find(&dest.host, dest.port, true))
                    .flatten()
            })
            .map(|k| k.key);
        let loaded = load_hops(store, secrets, &chain[1..], burner, &burner_keys);
        (dest.clone(), saved, known, loaded, plan, prompts.watch())
    };
    let mut forget = Forget {
        keys: &burner_keys,
        hosts: if burner {
            loaded
                .iter()
                .map(|l| (l.profile.host.clone(), l.profile.port))
                .chain([(dest.host.clone(), dest.port)])
                .collect()
        } else {
            vec![]
        },
        keep: false,
    };
    let (jumps, hops) = hops_of(loaded)?;
    let prompter = prompts.prompter(on_event.clone(), epoch, !burner);
    let (via, keep) = route::via(&plan, &tor, &prompter, !burner, &on_event).await?;
    let status_ch = on_event.clone();
    let status = move |s: &str| json(&status_ch, serde_json::json!({ "status": s }));
    // Without settings (an imported Profile): RDP shares the clipboard over its TLS, as mstsc
    // does; VNC, unencrypted, only when the user turns it on.
    let spec = dest
        .desktop
        .clone()
        .unwrap_or_else(|| profile::DesktopSpec {
            clipboard: dest.protocol == Protocol::Rdp,
            ..Default::default()
        });
    // Never for a Burner Session: nothing it copies is kept or shared.
    let clipboard = spec.clipboard && !burner;
    let on_update = to_pane(on_event.clone());
    let (d, p) = (dest.clone(), prompter.clone());
    let mut task = ssh::runtime().spawn(async move {
        let (via, hop_saves) = if hops.is_empty() {
            (via, Vec::new())
        } else {
            let (t, s) = ssh::jump_chain(via, hops, p.clone(), status.clone()).await?;
            (Via::Ssh(t), s)
        };
        status("authenticating");
        let opened = match d.protocol {
            Protocol::Rdp => {
                let c = rdp::connect(
                    rdp::Options {
                        via,
                        host: d.host.clone(),
                        port: d.port,
                        user: d.user.clone(),
                        domain: Some(spec.domain.clone()),
                        password: saved,
                        prompter: p,
                        offer_save: !burner,
                        known,
                        nla: spec.nla,
                        clipboard,
                        width,
                        height,
                    },
                    on_update,
                )
                .await?;
                let size = (c.width, c.height, String::new());
                (Desktop::Rdp(c.session), size, c.save)
            }
            _ => {
                let c = vnc::connect(
                    vnc::Options {
                        via,
                        host: d.host.clone(),
                        port: d.port,
                        password: saved,
                        prompter: p,
                        offer_save: !burner,
                        view_only: spec.view_only,
                        clipboard,
                    },
                    on_update,
                )
                .await?;
                let size = (c.width, c.height, c.name);
                (Desktop::Vnc(c.session), size, c.save)
            }
        };
        Ok::<_, Failure>((opened, hop_saves))
    });
    // Locking the Vault drops the login and the secrets it holds, whatever step it is at.
    let result = tokio::select! {
        r = &mut task => r.map_err(|e| other(e.to_string()))?,
        _ = locked.changed() => {
            task.abort();
            return Err(Failure::Cancelled);
        }
    };
    let ((session, (width, height, name), save), hop_saves) = match result {
        Ok(r) => r,
        Err(f) => {
            // The server that answered: a Jump Host, or the desktop's certificate.
            if let Failure::UnknownHost {
                host,
                port,
                key,
                fingerprint,
                ..
            } = &f
            {
                pending
                    .0
                    .lock()
                    .unwrap()
                    .insert(pending_key(host, *port, fingerprint), key.clone());
                forget.keep = true;
            }
            return Err(f);
        }
    };
    if !burner {
        save_hops(&vault, &jumps, hop_saves);
        if let Some(pw) = save {
            // Only if the Profile still points where this password was just accepted.
            let _ = save_secret(&vault, password_key(&dest.id), &pw, |e| {
                e.profiles.iter().any(|q| {
                    q.id == dest.id
                        && q.protocol == dest.protocol
                        && q.host == dest.host
                        && q.port == dest.port
                        && q.user == dest.user
                })
            });
        }
        route::keep(&vault, &plan, keep);
        let _ = remember_connection(&vault, &profile_id);
    }
    let id = sessions.next.fetch_add(1, Ordering::Relaxed) + 1;
    // Under the Vault's lock: a lock that came while connecting still wins (as for SSH).
    let _open = vault.open.lock().unwrap();
    if *locked.borrow() != epoch {
        session.close();
        return Err(Failure::Cancelled);
    }
    sessions
        .desktops
        .lock()
        .unwrap()
        .insert(id, Arc::new(session));
    if burner {
        sessions.burner.lock().unwrap().insert(id);
    }
    Ok(DesktopOpened {
        id,
        width,
        height,
        name,
    })
}

fn desktop(sessions: &Sessions, id: u32) -> Result<Arc<Desktop>, String> {
    sessions
        .desktops
        .lock()
        .unwrap()
        .get(&id)
        .cloned()
        .ok_or_else(|| "That Session has ended".into())
}

/// Keys, pointer, resize and clipboard from the Pane.
#[tauri::command]
pub fn desktop_input(sessions: State<'_, Sessions>, id: u32, input: Input) -> Result<(), String> {
    desktop(&sessions, id)?.send(input);
    Ok(())
}

/// The Pane drew the last frame: the next may come.
#[tauri::command]
pub fn desktop_ack(sessions: State<'_, Sessions>, id: u32) -> Result<(), String> {
    desktop(&sessions, id)?.ack();
    Ok(())
}
