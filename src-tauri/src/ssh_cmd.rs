//! SSH commands. The UI names a Profile by id; host, port, user, Known Host, key and saved
//! secrets come from the Vault, never from the UI. Questions for the user (password, key
//! passphrase, keyboard-interactive) go out on the Session's channel while the connection
//! waits, and come back through `ssh_prompt_answer`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::State;
use tauri::ipc::{Channel, InvokeResponseBody};
use terminax_core::flow::Flow;
use terminax_core::keys;
use terminax_core::profile::{self, Forward, Login, Profile};
use terminax_core::session::Size;
use terminax_core::ssh::forward::{self, Forwards};
use terminax_core::ssh::{
    self, Answer, Failure, Hop, KeyMaterial, KnownHost, Options, Prompter, Save, TLS_PREFIX, Target,
};
use terminax_core::telnet;
use tokio::sync::{oneshot, watch};
use zeroize::Zeroizing;

use crate::Sessions;
use crate::route::{self, OpenOpts, TorState};
use crate::vault_cmd::{
    VaultState, edit_vault, password_key, read_key_file, remember_connection, save_secret,
};
use terminax_core::vault::Store;

/// Known Hosts a Burner Session trusted (ADR 0015): in memory, kept only until its connection
/// is made, never in the Vault.
#[derive(Default)]
pub struct BurnerKeys(Mutex<Vec<KnownHost>>);

impl BurnerKeys {
    pub(crate) fn find(&self, host: &str, port: u16, tls: bool) -> Option<KnownHost> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .find(|k| k.host == host && k.port == port && k.is_tls() == tls)
            .cloned()
    }

    pub(crate) fn clear(&self) {
        self.0.lock().unwrap().clear();
    }

    pub(crate) fn forget(&self, host: &str, port: u16) {
        self.0
            .lock()
            .unwrap()
            .retain(|k| !(k.host == host && k.port == port));
    }
}

/// Forgets a Burner Session's trusted keys on every way out of its open, unless `keep` is set:
/// after an unknown host key, which the user may trust next, the others stay for that retry.
pub(crate) struct Forget<'a> {
    pub(crate) keys: &'a BurnerKeys,
    pub(crate) hosts: Vec<(String, u16)>,
    pub(crate) keep: bool,
}

impl Drop for Forget<'_> {
    fn drop(&mut self) {
        if !self.keep {
            for (h, p) in &self.hosts {
                self.keys.forget(h, *p);
            }
        }
    }
}

/// Host keys shown in a "Trust this host?" prompt, by host, port and fingerprint. Trusting
/// stores exactly the key the server presented with the fingerprint the user saw, never a key
/// the UI supplies, and a later connection presenting another key cannot take its place.
#[derive(Default)]
pub struct PendingKeys(pub(crate) Mutex<HashMap<String, String>>);

pub(crate) fn pending_key(host: &str, port: u16, fingerprint: &str) -> String {
    format!("{host}:{port} {fingerprint}")
}

/// Questions waiting for the user, by id.
#[derive(Default, Clone)]
pub struct Prompts(Arc<PromptsInner>);

#[derive(Default)]
pub struct PromptsInner {
    next: AtomicU64,
    /// Bumped when the Vault locks, under the Vault's lock: a login that read its secrets
    /// before then is dropped, and may not ask or use an answer.
    epoch: watch::Sender<u64>,
    waiting: Mutex<HashMap<u64, oneshot::Sender<Option<Answer>>>>,
}

/// An unanswered question gives up after this, so a forgotten prompt cannot hold a connection.
const PROMPT_TIMEOUT: Duration = Duration::from_secs(10 * 60);

impl Prompts {
    /// End every login already running. Call while holding the Vault's lock, so a login
    /// either read its secrets and its epoch before, or finds the Vault locked.
    pub fn cancel_all(&self) {
        self.0.epoch.send_modify(|e| *e += 1);
        // Dropping the senders ends each wait with no answer, so the login fails as cancelled.
        self.0.waiting.lock().unwrap().clear();
    }

    /// The current epoch and a receiver that wakes when it changes; take both under the Vault's lock.
    pub(crate) fn watch(&self) -> (u64, watch::Receiver<u64>) {
        let rx = self.0.epoch.subscribe();
        let epoch = *rx.borrow();
        (epoch, rx)
    }

    /// `offer_save` false hides every "Save in the Vault" choice (Burner Sessions).
    pub(crate) fn prompter(
        &self,
        ch: Channel<InvokeResponseBody>,
        epoch: u64,
        offer_save: bool,
    ) -> Prompter {
        let me = self.clone();
        Arc::new(move |mut p: ssh::Prompt| {
            p.offer_save &= offer_save;
            let me = me.clone();
            let ch = ch.clone();
            Box::pin(async move {
                let current = || *me.0.epoch.borrow() == epoch;
                if !current() {
                    return None;
                }
                let id = me.0.next.fetch_add(1, Ordering::Relaxed) + 1;
                let (tx, rx) = oneshot::channel();
                me.0.waiting.lock().unwrap().insert(id, tx);
                let msg = serde_json::json!({ "prompt": { "id": id, "prompt": p } });
                if ch.send(InvokeResponseBody::Json(msg.to_string())).is_err() {
                    me.0.waiting.lock().unwrap().remove(&id);
                    return None;
                }
                let answer = tokio::time::timeout(PROMPT_TIMEOUT, rx).await;
                me.0.waiting.lock().unwrap().remove(&id);
                answer
                    .ok()
                    .and_then(Result::ok)
                    .flatten()
                    .filter(|_| current())
            })
        })
    }
}

#[derive(Deserialize)]
pub struct AnswerIn {
    values: Vec<String>,
    save: bool,
}

/// The user's reply to a prompt; `None` cancels the login.
#[tauri::command]
pub fn ssh_prompt_answer(prompts: State<'_, Prompts>, id: u64, answer: Option<AnswerIn>) {
    if let Some(tx) = prompts.0.waiting.lock().unwrap().remove(&id) {
        let _ = tx.send(answer.map(|a| Answer {
            values: a.values.into_iter().map(Zeroizing::new).collect(),
            save: a.save,
        }));
    }
}

pub(crate) fn other(reason: impl Into<String>) -> Failure {
    Failure::Other {
        reason: reason.into(),
    }
}

/// What one hop needs from the Vault.
pub(crate) struct Loaded {
    pub(crate) profile: Profile,
    known: Option<KnownHost>,
    saved: Option<Zeroizing<String>>,
    key: Option<keys::KeyEntry>,
    key_text: Option<Zeroizing<String>>,
    passphrase: Option<Zeroizing<String>>,
}

/// What each SSH hop of `chain` (destination first, as `profile::chain` gives it) needs from the
/// Vault, outermost Jump Host first. `secrets` is empty for a quick connect.
pub(crate) fn load_hops(
    store: &Store,
    secrets: &Store,
    chain: &[&Profile],
    burner: bool,
    burner_keys: &BurnerKeys,
) -> Vec<Loaded> {
    let secret = |name: String| {
        secrets
            .secrets
            .get(&name)
            .map(|s| Zeroizing::new(s.clone()))
    };
    chain
        .iter()
        .rev()
        .map(|p| {
            let key = p
                .key
                .as_ref()
                .and_then(|k| store.keys.iter().find(|e| &e.id == k))
                .cloned();
            Loaded {
                known: store
                    .known_hosts
                    .iter()
                    .find(|k| k.host == p.host && k.port == p.port && !k.is_tls())
                    .cloned()
                    .or_else(|| {
                        burner
                            .then(|| burner_keys.find(&p.host, p.port, false))
                            .flatten()
                    }),
                saved: secret(password_key(&p.id)),
                key_text: key.as_ref().and_then(|e| secret(keys::secret_name(&e.id))),
                passphrase: key
                    .as_ref()
                    .and_then(|e| secret(keys::passphrase_name(&e.id))),
                key,
                profile: (*p).clone(),
            }
        })
        .collect()
}

/// The hops to log in to, with their Profiles. Reads key files, so call it outside the Vault's lock.
pub(crate) fn hops_of(loaded: Vec<Loaded>) -> Result<(Vec<Profile>, Vec<Hop>), Failure> {
    let mut profiles = Vec::with_capacity(loaded.len());
    let mut hops = Vec::with_capacity(loaded.len());
    for l in loaded {
        // Only read a key file when a key login will be tried.
        let key = match l.key {
            Some(e) if l.profile.logins.contains(&Login::Key) => {
                let text = match (&e.path, l.key_text) {
                    (Some(path), _) => read_key_file(path).map_err(other)?,
                    (None, Some(t)) => t,
                    (None, None) => {
                        return Err(other("The key's contents are missing from the Vault"));
                    }
                };
                Some(KeyMaterial {
                    id: e.id,
                    name: e.name,
                    text,
                    passphrase: l.passphrase,
                })
            }
            _ => None,
        };
        let p = &l.profile;
        hops.push(Hop {
            target: Target {
                host: p.host.clone(),
                port: p.port,
                user: p.user.clone(),
            },
            known: l.known,
            methods: p.logins.clone(),
            password: l.saved,
            key,
        });
        profiles.push(l.profile);
    }
    Ok((profiles, hops))
}

/// Saves what the user asked to keep at each hop. The Session is up either way; a failed save
/// only means being asked again next time.
pub(crate) fn save_hops(vault: &VaultState, profiles: &[Profile], saves: Vec<(usize, Save)>) {
    for (hop, save) in saves {
        let p = &profiles[hop];
        let _ = match save {
            // Only if the Profile still points where this password was just accepted.
            Save::Password(pw) => save_secret(vault, password_key(&p.id), &pw, |e| {
                e.profiles.iter().any(|q| {
                    q.id == p.id
                        && q.protocol == p.protocol
                        && q.host == p.host
                        && q.port == p.port
                        && q.user == p.user
                })
            }),
            Save::Passphrase { key_id, value } => {
                save_secret(vault, keys::passphrase_name(&key_id), &value, |e| {
                    e.keys.iter().any(|k| k.id == key_id)
                })
            }
        };
    }
}

/// A Profile error's message without the "invalid Profile" prefix, for the user.
pub fn reason(e: terminax_core::Error) -> String {
    match e {
        terminax_core::Error::Profile(m) => m,
        e => e.to_string(),
    }
}

#[derive(Serialize)]
pub struct Opened {
    id: u32,
    method: Login,
}

#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn ssh_open(
    app: tauri::AppHandle,
    sessions: State<'_, Sessions>,
    vault: State<'_, VaultState>,
    pending: State<'_, PendingKeys>,
    prompts: State<'_, Prompts>,
    tor: State<'_, TorState>,
    burner_keys: State<'_, BurnerKeys>,
    profile_id: String,
    cols: u16,
    rows: u16,
    opts: Option<OpenOpts>,
    on_event: Channel<InvokeResponseBody>,
) -> Result<Opened, Failure> {
    let opts = opts.unwrap_or_default();
    let burner = opts.burner;
    let adhoc = opts.adhoc(profile::Protocol::Ssh)?;
    let profile_id = adhoc.as_ref().map_or(profile_id, |p| p.id.clone());
    // Everything comes from one look at the Vault, under its lock (see `Prompts::watch`).
    let (loaded, plan, (epoch, mut locked)) = {
        let open = vault.open.lock().unwrap();
        // A quick connect too: its host key is checked against the saved Known Hosts.
        let store = &open
            .as_ref()
            .ok_or_else(|| other("Unlock the Vault to connect"))?
            .store;
        // A quick connect reads no secret: its password and proxy password are asked for.
        let empty = Store::default();
        let secrets = if adhoc.is_some() { &empty } else { store };
        let all = adhoc.clone().map(|p| vec![p]);
        let all = all.as_deref().unwrap_or(&store.profiles);
        let chain = profile::chain(all, &profile_id).map_err(|e| other(reason(e)))?;
        if chain[0].protocol != profile::Protocol::Ssh {
            return Err(other("This Profile does not use SSH"));
        }
        // The route carries the first hop (ADR 0013): the destination's, or if it goes direct,
        // the outermost Jump Host's own, so a Jump Host set to a proxy is never reached around it.
        let first = match &chain[0].route {
            profile::Route::Direct => *chain.last().expect("a chain has its destination"),
            _ => chain[0],
        };
        let mut plan = route::plan(secrets, first, opts.tor_once);
        plan.isolation = chain[0].id.clone();
        let loaded = load_hops(store, secrets, &chain, burner, &burner_keys);
        (loaded, plan, prompts.watch())
    };
    let mut forget = Forget {
        keys: &burner_keys,
        hosts: if burner {
            loaded
                .iter()
                .map(|l| (l.profile.host.clone(), l.profile.port))
                .collect()
        } else {
            vec![]
        },
        keep: false,
    };
    let (profiles, hops) = hops_of(loaded)?;

    let prompter = prompts.prompter(on_event.clone(), epoch, !burner);
    let (via, keep) = route::via(&plan, &tor, &prompter, !burner, &on_event).await?;
    let x11 = profiles.last().and_then(|p| p.x11).map(|f| {
        let display = crate::load_config(&app).terminal.x11_display;
        let ch = on_event.clone();
        terminax_core::x11::X11::prepare(Some(&display), f.trusted, None, move |n| {
            let _ = ch.send(InvokeResponseBody::Json(
                serde_json::json!({ "x11": n }).to_string(),
            ));
        })
    });
    let opts = Options {
        route: via,
        hops,
        agent_socket: None,
        prompter,
        size: Size { cols, rows },
        flow: Arc::new(Flow::default()),
        x11,
    };
    let forward_ch = on_event.clone();
    let status_ch = on_event.clone();
    let status = move |s: &str| {
        let _ = status_ch.send(InvokeResponseBody::Json(
            serde_json::json!({ "status": s }).to_string(),
        ));
    };
    // A Burner Session gets no log slot: nothing can ever log it.
    let log = (!burner).then(crate::LogSlot::default);
    let events = crate::output(on_event, log.clone());
    let mut task = ssh::runtime().spawn(ssh::connect(opts, status, events));
    // Locking the Vault drops the login and the secrets it holds, whatever step it is at.
    let result = tokio::select! {
        r = &mut task => r.map_err(|e| other(e.to_string()))?,
        _ = locked.changed() => {
            task.abort();
            return Err(Failure::Cancelled);
        }
    };

    let connected = match result {
        Ok(c) => c,
        Err(f) => {
            // The hop that answered: a Jump Host or the destination.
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
    // The Session is up either way; a failed save only means being asked again next time.
    // A Burner Session saves nothing (ADR 0015).
    if !burner {
        save_hops(&vault, &profiles, connected.saves);
    }
    // A Burner's trusted keys go when `forget` drops: they were for this connection only.
    if !burner {
        route::keep(&vault, &plan, keep);
        // The Session is up even if this fails; it only orders the command palette.
        let _ = remember_connection(&vault, &profile_id);
    }
    let id = sessions.next.fetch_add(1, Ordering::Relaxed) + 1;
    {
        // Under the Vault's lock: a lock that came after the login finished still wins.
        let _open = vault.open.lock().unwrap();
        if *locked.borrow() != epoch {
            return Err(Failure::Cancelled);
        }
        // The destination is the last hop, as the Vault had it when this login began.
        let dest = profiles
            .last()
            .map(|p| format!("{}@{}:{}", p.user, p.host, p.port))
            .unwrap_or_default();
        // The Profile's forwards start now that it is logged in (ADR 0017).
        let forwards = Forwards::new(
            connected.link.clone(),
            Arc::new(move |s: &forward::Status| {
                let _ = forward_ch.send(InvokeResponseBody::Json(
                    serde_json::json!({ "forward": s }).to_string(),
                ));
            }),
        );
        for f in profiles
            .last()
            .map(|p| p.forwards.clone())
            .unwrap_or_default()
        {
            let _ = forwards.add(f);
        }
        sessions
            .forwards
            .lock()
            .unwrap()
            .insert(id, Arc::new(forwards));
        sessions
            .links
            .lock()
            .unwrap()
            .insert(id, (connected.link, dest));
        sessions
            .live
            .lock()
            .unwrap()
            .insert(id, Box::new(connected.session));
        if burner {
            sessions.burner.lock().unwrap().insert(id);
        }
        if let Some(log) = log {
            sessions.logs.lock().unwrap().insert(id, log);
        }
    }
    Ok(Opened {
        id,
        method: connected.method,
    })
}

/// Whether Profile `id` may be reached over Telnet at `host:port` now. The server the warning
/// named, and consent given for it: as for plain FTP, enforced here, so a stale or skipped
/// warning never sends keystrokes in the clear.
fn telnet_allowed<'a>(
    profiles: &'a [profile::Profile],
    id: &str,
    host: &str,
    port: u16,
    accept_plain: bool,
) -> Result<&'a profile::Profile, Failure> {
    let p = profiles
        .iter()
        .find(|p| p.id == id)
        .ok_or_else(|| other("This Profile no longer exists"))?;
    if p.protocol != profile::Protocol::Telnet {
        return Err(other("This Profile does not use Telnet"));
    }
    if (p.host.as_str(), p.port) != (host, port) {
        return Err(other(
            "This Profile changed: close the Tab and open it again",
        ));
    }
    if !p.plain_ok && !accept_plain {
        return Err(other(
            "Telnet is not encrypted: accept the warning to connect",
        ));
    }
    Ok(p)
}

/// Open a Telnet Session for Profile `profile_id` (ADR 0011) at the `host` and `port` the
/// plaintext warning named, once accepted (`accept_plain`) or turned off for the Profile.
/// Nothing from the Vault but the address is used.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn telnet_open(
    sessions: State<'_, Sessions>,
    vault: State<'_, VaultState>,
    prompts: State<'_, Prompts>,
    tor: State<'_, TorState>,
    profile_id: String,
    host: String,
    port: u16,
    accept_plain: bool,
    cols: u16,
    rows: u16,
    opts: Option<OpenOpts>,
    on_event: Channel<InvokeResponseBody>,
) -> Result<u32, Failure> {
    let opts = opts.unwrap_or_default();
    let burner = opts.burner;
    let adhoc = opts.adhoc(profile::Protocol::Telnet)?;
    let profile_id = adhoc.as_ref().map_or(profile_id, |p| p.id.clone());
    let (plan, (epoch, mut locked)) = {
        let open = vault.open.lock().unwrap();
        // Every Session needs the Vault unlocked, a quick connect too (ADR 0015).
        let store = &open
            .as_ref()
            .ok_or_else(|| other("Unlock the Vault to connect"))?
            .store;
        // A quick connect reads no secret: its password and proxy password are asked for.
        let empty = Store::default();
        let secrets = if adhoc.is_some() { &empty } else { store };
        let all = adhoc.clone().map(|p| vec![p]);
        let all = all.as_deref().unwrap_or(&store.profiles);
        let p = telnet_allowed(all, &profile_id, &host, port, accept_plain)?;
        (route::plan(secrets, p, opts.tor_once), prompts.watch())
    };
    let prompter = prompts.prompter(on_event.clone(), epoch, !burner);
    let (via, keep) = route::via(&plan, &tor, &prompter, !burner, &on_event).await?;
    // A Burner Session gets no log slot: nothing can ever log it.
    let log = (!burner).then(crate::LogSlot::default);
    let events = crate::output(on_event, log.clone());
    let size = Size { cols, rows };
    let mut task = ssh::runtime().spawn(async move {
        telnet::connect(&via, &host, port, size, Arc::new(Flow::default()), events).await
    });
    let session = tokio::select! {
        r = &mut task => r.map_err(|e| other(e.to_string()))??,
        _ = locked.changed() => {
            task.abort();
            return Err(Failure::Cancelled);
        }
    };
    if !burner {
        route::keep(&vault, &plan, keep);
        let _ = remember_connection(&vault, &profile_id);
    }
    let id = sessions.next.fetch_add(1, Ordering::Relaxed) + 1;
    // Under the Vault's lock: a lock that came while connecting still wins (as for SSH).
    let _open = vault.open.lock().unwrap();
    if *locked.borrow() != epoch {
        return Err(Failure::Cancelled);
    }
    sessions.live.lock().unwrap().insert(id, Box::new(session));
    if burner {
        sessions.burner.lock().unwrap().insert(id);
    }
    if let Some(log) = log {
        sessions.logs.lock().unwrap().insert(id, log);
    }
    Ok(id)
}

fn forwards_of(sessions: &Sessions, session: u32) -> Result<Arc<Forwards>, String> {
    sessions
        .forwards
        .lock()
        .unwrap()
        .get(&session)
        .cloned()
        .ok_or_else(|| "This Session has ended".into())
}

/// Add a forward to a live SSH Session, for its lifetime only: it is never saved.
#[tauri::command]
pub fn forward_add(
    sessions: State<'_, Sessions>,
    session: u32,
    forward: Forward,
) -> Result<u32, String> {
    forwards_of(&sessions, session)?
        .add(forward)
        .map_err(reason)
}

#[tauri::command]
pub fn forward_remove(sessions: State<'_, Sessions>, session: u32, id: u32) -> Result<(), String> {
    forwards_of(&sessions, session)?.remove(id);
    Ok(())
}

/// Stop (`on` false) or start a forward again.
#[tauri::command]
pub fn forward_set(
    sessions: State<'_, Sessions>,
    session: u32,
    id: u32,
    on: bool,
) -> Result<(), String> {
    let f = forwards_of(&sessions, session)?;
    if on {
        f.start(id)
    } else {
        f.stop(id)
    }
    Ok(())
}

#[tauri::command]
pub fn forward_list(
    sessions: State<'_, Sessions>,
    session: u32,
) -> Result<Vec<forward::Status>, String> {
    Ok(forwards_of(&sessions, session)?.list())
}

/// Trust the key the server presented with `fingerprint`. A host that already has a Known
/// Host keeps it: a changed key is never replaced from here.
#[tauri::command]
pub fn known_host_trust(
    vault: State<'_, VaultState>,
    pending: State<'_, PendingKeys>,
    burner_keys: State<'_, BurnerKeys>,
    host: String,
    port: u16,
    fingerprint: String,
    burner: Option<bool>,
) -> Result<(), String> {
    trust(
        &vault,
        &pending,
        &burner_keys,
        host,
        port,
        &fingerprint,
        burner.unwrap_or(false),
    )
}

fn trust(
    vault: &VaultState,
    pending: &PendingKeys,
    burner_keys: &BurnerKeys,
    host: String,
    port: u16,
    fingerprint: &str,
    burner: bool,
) -> Result<(), String> {
    let key = pending
        .0
        .lock()
        .unwrap()
        .remove(&pending_key(&host, port, fingerprint))
        .ok_or("The host presented a different key; connect again")?;
    if burner {
        // In memory only (ADR 0015), but never over a key the Vault already trusts.
        let open = vault.open.lock().unwrap();
        let v = open.as_ref().ok_or("Unlock the Vault first")?;
        if already_trusted(&v.store.known_hosts, &host, port, &key) {
            return Err("This host already has a different trusted key".into());
        }
        let k = KnownHost { host, port, key };
        let mut keys = burner_keys.0.lock().unwrap();
        keys.retain(|x| !(x.host == k.host && x.port == k.port && x.is_tls() == k.is_tls()));
        keys.push(k);
        return Ok(());
    }
    edit_vault(vault, |e| {
        if already_trusted(e.known_hosts, &host, port, &key) {
            return Err("This host already has a different trusted key".into());
        }
        e.known_hosts.push(KnownHost { host, port, key });
        Ok(())
    })
}

/// Whether `host:port` already has a trusted key of the same kind as `key`. An FTPS
/// certificate and an SSH host key at one address are separate entries.
fn already_trusted(known: &[KnownHost], host: &str, port: u16, key: &str) -> bool {
    let tls = key.starts_with(TLS_PREFIX);
    known
        .iter()
        .any(|k| k.host == host && k.port == port && k.is_tls() == tls)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn telnet_connects_only_where_and_as_the_warning_said() {
        let t: profile::Profile = serde_json::from_value(serde_json::json!({
            "id": "t", "name": "T", "protocol": "telnet", "host": "h", "port": 23, "logins": [],
        }))
        .unwrap();
        let ok = |p: &profile::Profile, host, port, accept| {
            telnet_allowed(std::slice::from_ref(p), "t", host, port, accept)
                .map(|_| ())
                .map_err(|e| e.to_string())
        };
        assert!(
            ok(&t, "h", 23, false)
                .unwrap_err()
                .contains("not encrypted"),
            "no consent, none given"
        );
        assert!(ok(&t, "h", 23, true).is_ok(), "accepted just now");
        assert!(
            ok(&t, "other", 23, true).unwrap_err().contains("changed"),
            "the Profile moved"
        );
        assert!(ok(&t, "h", 2323, true).unwrap_err().contains("changed"));
        let kept = profile::Profile {
            plain_ok: true,
            ..t.clone()
        };
        assert!(
            ok(&kept, "h", 23, false).is_ok(),
            "turned off for this Profile"
        );
        let ssh = profile::Profile {
            protocol: profile::Protocol::Ssh,
            ..t.clone()
        };
        assert!(
            ok(&ssh, "h", 23, true)
                .unwrap_err()
                .contains("does not use Telnet")
        );
        assert!(telnet_allowed(&[], "t", "h", 23, true).is_err());
    }

    #[test]
    fn a_burner_trust_stays_in_memory_and_the_vault_file_is_untouched() {
        let vault = crate::vault_cmd::tests::unlocked("burner-trust");
        let file = std::env::temp_dir()
            .join(format!("terminax-cmd-{}-burner-trust", std::process::id()))
            .join("vault.bin");
        let before = std::fs::read(&file).unwrap();
        let (pending, keys) = (PendingKeys::default(), BurnerKeys::default());
        pending
            .0
            .lock()
            .unwrap()
            .insert(pending_key("h", 22, "fp"), "ssh-ed25519 AAAA".into());
        trust(&vault, &pending, &keys, "h".into(), 22, "fp", true).unwrap();
        assert_eq!(
            std::fs::read(&file).unwrap(),
            before,
            "not one byte written"
        );
        let v = vault.open.lock().unwrap();
        assert!(v.as_ref().unwrap().store.known_hosts.is_empty());
        drop(v);
        assert_eq!(keys.find("h", 22, false).unwrap().key, "ssh-ed25519 AAAA");
        assert!(
            keys.find("h", 22, true).is_none(),
            "a host key is no certificate"
        );
        keys.forget("h", 22);
        assert!(
            keys.find("h", 22, false).is_none(),
            "forgotten once connected"
        );

        // Trusting the same key twice keeps one entry.
        for _ in 0..2 {
            pending
                .0
                .lock()
                .unwrap()
                .insert(pending_key("h", 22, "fp"), "ssh-ed25519 AAAA".into());
            trust(&vault, &pending, &keys, "h".into(), 22, "fp", true).unwrap();
        }
        assert_eq!(keys.0.lock().unwrap().len(), 1);
        keys.clear();

        // The same trust, not as a Burner, is saved.
        pending
            .0
            .lock()
            .unwrap()
            .insert(pending_key("h", 22, "fp"), "ssh-ed25519 AAAA".into());
        trust(&vault, &pending, &keys, "h".into(), 22, "fp", false).unwrap();
        assert_ne!(std::fs::read(&file).unwrap(), before);

        // A Burner never trusts over a key the Vault already has for that host.
        pending
            .0
            .lock()
            .unwrap()
            .insert(pending_key("h", 22, "fp2"), "ssh-ed25519 BBBB".into());
        assert!(trust(&vault, &pending, &keys, "h".into(), 22, "fp2", true).is_err());
        assert!(keys.find("h", 22, false).is_none());
    }

    #[test]
    fn a_burner_prompt_never_offers_to_save() {
        let prompts = Prompts::default();
        let sent = Arc::new(Mutex::new(String::new()));
        let log = sent.clone();
        let ch = Channel::new(move |m| {
            if let InvokeResponseBody::Json(j) = m {
                log.lock().unwrap().push_str(&j);
            }
            Ok(())
        });
        let ask = prompts.prompter(ch, prompts.watch().0, false);
        let rt = ssh::runtime();
        let waiting = rt.spawn(ask(ssh::Prompt {
            offer_save: true,
            ..prompt()
        }));
        // The prompt went out with the choice hidden; cancel it.
        while prompts.0.waiting.lock().unwrap().is_empty() {
            std::thread::yield_now();
        }
        prompts.cancel_all();
        assert!(rt.block_on(waiting).unwrap().is_none());
        let sent = sent.lock().unwrap();
        assert!(sent.contains("\"offerSave\":false"), "{sent}");
    }

    #[test]
    fn a_quick_connect_is_a_burner_straight_to_its_host() {
        let p: profile::Profile = serde_json::from_value(serde_json::json!({
            "id": "quick", "name": "q", "host": "h", "port": 22, "user": "u",
            "logins": ["agent", "password"],
        }))
        .unwrap();
        let opts = |burner, p: &profile::Profile| OpenOpts {
            tor_once: false,
            burner,
            adhoc: Some(p.clone()),
        };
        let quick = opts(true, &p)
            .adhoc(profile::Protocol::Ssh)
            .unwrap()
            .unwrap();
        assert!(
            quick.id.starts_with("quick-connect:"),
            "never a saved Profile's id: {}",
            quick.id
        );
        let again = opts(true, &p)
            .adhoc(profile::Protocol::Ssh)
            .unwrap()
            .unwrap();
        assert_ne!(quick.id, again.id);
        assert!(
            opts(false, &p).adhoc(profile::Protocol::Ssh).is_err(),
            "never saved, so Burner only"
        );
        assert!(opts(true, &p).adhoc(profile::Protocol::Telnet).is_err());
        let jump = profile::Profile {
            jump: Some("x".into()),
            ..p.clone()
        };
        assert!(opts(true, &jump).adhoc(profile::Protocol::Ssh).is_err());
        let bad = profile::Profile {
            host: "a b".into(),
            ..p
        };
        assert!(opts(true, &bad).adhoc(profile::Protocol::Ssh).is_err());
    }

    #[test]
    fn a_certificate_and_a_host_key_are_trusted_separately() {
        let ssh_key = KnownHost {
            host: "h".into(),
            port: 21,
            key: "ssh-ed25519 AAAA".into(),
        };
        let cert = format!("{TLS_PREFIX}ab12");
        assert!(!already_trusted(
            std::slice::from_ref(&ssh_key),
            "h",
            21,
            &cert
        ));
        assert!(already_trusted(
            std::slice::from_ref(&ssh_key),
            "h",
            21,
            "ssh-rsa BBBB"
        ));
        let both = [
            ssh_key,
            KnownHost {
                host: "h".into(),
                port: 21,
                key: cert,
            },
        ];
        assert!(already_trusted(
            &both,
            "h",
            21,
            &format!("{TLS_PREFIX}cd34")
        ));
        assert!(!already_trusted(
            &both,
            "h",
            22,
            &format!("{TLS_PREFIX}cd34")
        ));
    }

    fn prompt() -> ssh::Prompt {
        ssh::Prompt {
            hop: "alice@h".into(),
            title: "t".into(),
            instructions: String::new(),
            fields: vec![],
            offer_save: false,
            error: None,
        }
    }

    #[test]
    fn locking_cancels_waiting_and_later_prompts() {
        let prompts = Prompts::default();
        let ask = prompts.prompter(Channel::new(|_| Ok(())), prompts.watch().0, true);
        let rt = ssh::runtime();
        let waiting = rt.spawn(ask(prompt()));
        while prompts.0.waiting.lock().unwrap().is_empty() {
            std::thread::yield_now();
        }
        prompts.cancel_all();
        assert!(
            rt.block_on(waiting).unwrap().is_none(),
            "a waiting prompt ends unanswered"
        );
        assert!(
            rt.block_on(ask(prompt())).is_none(),
            "a login from before the lock cannot ask again"
        );

        // A login started after the lock asks as usual.
        let fresh = prompts.prompter(Channel::new(|_| Ok(())), prompts.watch().0, true);
        let asked = rt.spawn(fresh(prompt()));
        let id = loop {
            if let Some(id) = prompts.0.waiting.lock().unwrap().keys().next().copied() {
                break id;
            }
            std::thread::yield_now();
        };
        let tx = prompts.0.waiting.lock().unwrap().remove(&id).unwrap();
        let _ = tx.send(Some(Answer {
            values: vec![],
            save: false,
        }));
        assert!(rt.block_on(asked).unwrap().is_some());
    }
}
