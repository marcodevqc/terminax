//! Vault commands. Argon2 takes ~0.2-1 s, so every unlock runs on a blocking thread.

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::Duration;

use serde::Serialize;
use std::collections::BTreeMap;
use tauri::{AppHandle, Manager, State};
use terminax_core::Error;
use terminax_core::highlight::Rules;
use terminax_core::profile::{Profile, SharedLogin};
use terminax_core::snippet::Snippet;
use terminax_core::workspace::Workspace;

use terminax_core::keys::{self, KeyEntry};
use terminax_core::profile;
use terminax_core::ssh::KnownHost;
use terminax_core::vault::{Store, Vault};
use zeroize::Zeroizing;

pub(crate) type CmdResult<T> = Result<T, String>;

#[derive(Default)]
pub struct VaultState {
    pub open: Mutex<Option<Vault>>,
    failures: AtomicU32,
    /// Bumped by every lock. Slow operations note it first and install their Vault only if
    /// no lock happened meanwhile, so a lock can never be undone by an unlock in flight.
    generation: AtomicU64,
    /// Set while a password change runs. It saves a copy of the store outside the lock, so any
    /// other write in that window would be lost or saved under the old password.
    changing: AtomicBool,
}

/// Clears `changing` however the password change ends.
struct Changing<'a>(&'a AtomicBool);
impl Drop for Changing<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

impl VaultState {
    fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    fn install(&self, since: u64, v: Vault) -> CmdResult<()> {
        let mut open = self.open.lock().unwrap();
        if self.generation() != since {
            return Err("The Vault was locked while this was running".into());
        }
        // A Vault read before a password change finishes holds the old key; saving it later
        // would undo the change. The change installs its own result (see vault_change_password).
        if self.changing.load(Ordering::SeqCst) {
            return Err("The master password is being changed; try again in a moment".into());
        }
        *open = Some(v);
        Ok(())
    }
}

#[derive(Serialize)]
pub struct VaultStatus {
    exists: bool,
    unlocked: bool,
    keychain: bool,
}

const KEYCHAIN_SERVICE: &str = "app.terminax";
const KEYCHAIN_USER: &str = "vault-data-key";

fn keychain() -> Option<keyring::Entry> {
    keyring::Entry::new(KEYCHAIN_SERVICE, KEYCHAIN_USER).ok()
}

fn vault_path(app: &AppHandle) -> CmdResult<PathBuf> {
    Ok(app
        .path()
        .app_config_dir()
        .map_err(|e| e.to_string())?
        .join("vault.bin"))
}

/// Run Argon2 work off the async runtime.
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> terminax_core::Result<T> + Send + 'static,
) -> CmdResult<T> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn vault_status(app: AppHandle, state: State<'_, VaultState>) -> CmdResult<VaultStatus> {
    Ok(VaultStatus {
        exists: vault_path(&app)?.exists(),
        unlocked: state.open.lock().unwrap().is_some(),
        keychain: keychain().is_some_and(|k| k.get_secret().is_ok()),
    })
}

#[tauri::command]
pub async fn vault_create(
    app: AppHandle,
    state: State<'_, VaultState>,
    password: String,
) -> CmdResult<()> {
    let password = Zeroizing::new(password);
    if password.chars().count() < 8 {
        return Err("Use at least 8 characters".into());
    }
    let since = state.generation();
    let path = vault_path(&app)?;
    let v = blocking(move || Vault::create(&path, &password)).await?;
    state.install(since, v)
}

#[tauri::command]
pub async fn vault_unlock(
    app: AppHandle,
    state: State<'_, VaultState>,
    password: String,
) -> CmdResult<()> {
    let password = Zeroizing::new(password);
    // Noted before the back-off wait, so a lock during the wait is honoured too.
    let since = state.generation();
    // After 3 misses each try waits longer (1, 2, 4 ... 30 s), slowing a guesser at the keyboard.
    let misses = state.failures.load(Ordering::SeqCst);
    if misses >= 3 {
        let secs = 1u64 << (misses - 3).min(5);
        tokio_sleep(Duration::from_secs(secs.min(30))).await;
    }
    let path = vault_path(&app)?;
    match blocking(move || Vault::unlock(&path, &password)).await {
        Ok(v) => {
            state.failures.store(0, Ordering::SeqCst);
            state.install(since, v)
        }
        Err(e) => {
            if e == Error::WrongPassword.to_string() {
                state.failures.fetch_add(1, Ordering::SeqCst);
            }
            Err(e)
        }
    }
}

async fn tokio_sleep(d: Duration) {
    let _ = tauri::async_runtime::spawn_blocking(move || std::thread::sleep(d)).await;
}

/// Unlock with the key held in the OS keychain. `false` (not an error) when there is none or
/// it no longer fits, so the UI simply shows the password field.
#[tauri::command]
pub async fn vault_unlock_keychain(
    app: AppHandle,
    state: State<'_, VaultState>,
) -> CmdResult<bool> {
    let Some(secret) = keychain().and_then(|k| k.get_secret().ok()) else {
        return Ok(false);
    };
    let secret = Zeroizing::new(secret);
    let since = state.generation();
    let path = vault_path(&app)?;
    match blocking(move || Vault::unlock_with_key(&path, &secret)).await {
        Ok(v) => Ok(state.install(since, v).is_ok()),
        Err(_) => Ok(false),
    }
}

#[tauri::command]
pub fn vault_lock(
    state: State<'_, VaultState>,
    prompts: State<'_, crate::ssh_cmd::Prompts>,
    sftps: State<'_, crate::sftp_cmd::Sftps>,
    burner_keys: State<'_, crate::ssh_cmd::BurnerKeys>,
) {
    let mut open = state.open.lock().unwrap();
    burner_keys.clear();
    // Under the same lock that logins read secrets under: none finishes on a pre-lock read.
    prompts.cancel_all();
    // FTP Sessions keep their password to open more connections; it goes with the Vault.
    for (_, fs, _) in sftps.live.lock().unwrap().values() {
        fs.forget_password();
    }
    state.generation.fetch_add(1, Ordering::SeqCst);
    // Dropping the Vault wipes its keys and contents.
    open.take();
}

#[tauri::command]
pub async fn vault_change_password(
    app: AppHandle,
    state: State<'_, VaultState>,
    current: String,
    new: String,
) -> CmdResult<()> {
    let (current, new) = (Zeroizing::new(current), Zeroizing::new(new));
    if new.chars().count() < 8 {
        return Err("Use at least 8 characters".into());
    }
    if state.changing.swap(true, Ordering::SeqCst) {
        return Err("A password change is already running".into());
    }
    let _changing = Changing(&state.changing);
    let since = state.generation();
    if state.open.lock().unwrap().is_none() {
        return Err("Unlock the Vault first".into());
    }
    // Proves the current password, then works on that fresh copy with the live contents.
    let path = vault_path(&app)?;
    let mut v = blocking(move || Vault::unlock(&path, &current)).await?;
    {
        let open = state.open.lock().unwrap();
        // Locked meanwhile: abort rather than save anything (never an empty store over the file).
        match open.as_ref() {
            Some(live) if state.generation() == since => v.store = live.store.clone(),
            _ => return Err("The Vault was locked while this was running".into()),
        }
    }
    let v = blocking(move || v.change_password(&new).map(|_| v)).await?;
    // The data key rotated: a stored keychain copy must follow, or be dropped.
    if let Some(k) = keychain().filter(|k| k.get_secret().is_ok())
        && k.set_secret(&v.data_key()).is_err()
    {
        let _ = k.delete_credential();
    }
    // The file already has the new password; if a lock came in meanwhile, just stay locked.
    let mut open = state.open.lock().unwrap();
    if state.generation() == since {
        *open = Some(v);
    }
    // Unlocks still in flight read the file under the old password: make them fail.
    state.generation.fetch_add(1, Ordering::SeqCst);
    Ok(())
}

#[tauri::command]
pub fn vault_set_keychain(state: State<'_, VaultState>, enabled: bool) -> CmdResult<()> {
    let k = keychain().ok_or("No system keychain is available")?;
    if !enabled {
        return match k.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(e.to_string()),
        };
    }
    let guard = state.open.lock().unwrap();
    let v = guard.as_ref().ok_or("Unlock the Vault first")?;
    k.set_secret(&v.data_key())
        .map_err(|e| format!("The system keychain refused the key: {e}"))
}

/// Changes to `secrets` during one [`edit_vault`], remembered so a failed save can undo them.
pub struct Secrets<'a> {
    map: &'a mut BTreeMap<String, String>,
    /// Each key with the value it had before, in order.
    undo: Vec<(String, Option<Zeroizing<String>>)>,
}

impl Secrets<'_> {
    pub fn set(&mut self, key: String, value: &str) {
        let before = self
            .map
            .insert(key.clone(), value.to_owned())
            .map(Zeroizing::new);
        self.undo.push((key, before));
    }

    pub fn remove(&mut self, key: &str) {
        if let Some(before) = self.map.remove(key) {
            self.undo
                .push((key.to_owned(), Some(Zeroizing::new(before))));
        }
    }
}

/// The parts of the store an edit may change.
pub struct Edit<'a> {
    pub profiles: &'a mut Vec<Profile>,
    pub known_hosts: &'a mut Vec<KnownHost>,
    pub keys: &'a mut Vec<KeyEntry>,
    /// Profile ids connected to, most recent first.
    pub history: &'a mut Vec<String>,
    pub transfers: &'a mut Vec<terminax_core::transfer::Transfer>,
    pub logins: &'a mut Vec<SharedLogin>,
    pub secrets: Secrets<'a>,
}

/// Change the unlocked store and save. If `f` fails or the save fails, everything `f` changed
/// is put back, so memory never holds changes the file does not. Secrets are not copied: only
/// the ones `f` touched are remembered, and wiped when no longer needed.
pub fn edit_vault<R>(
    state: &VaultState,
    f: impl FnOnce(&mut Edit) -> CmdResult<R>,
) -> CmdResult<R> {
    let mut open = state.open.lock().unwrap();
    // Checked under the lock: the password change sets it before taking its copy of the store.
    if state.changing.load(Ordering::SeqCst) {
        return Err("The master password is being changed; try again in a moment".into());
    }
    let v = open.as_mut().ok_or("Unlock the Vault first")?;
    let before = (
        v.store.profiles.clone(),
        v.store.known_hosts.clone(),
        v.store.keys.clone(),
        v.store.history.clone(),
        v.store.transfers.clone(),
        v.store.logins.clone(),
    );
    let Store {
        profiles,
        known_hosts,
        keys,
        history,
        transfers,
        logins,
        secrets,
        workspace: _,
        snippets: _,
        rules: _,
    } = &mut v.store;
    let mut e = Edit {
        profiles,
        known_hosts,
        keys,
        history,
        transfers,
        logins,
        secrets: Secrets {
            map: secrets,
            undo: Vec::new(),
        },
    };
    let result = f(&mut e);
    let undo = e.secrets.undo;
    let result = result.and_then(|r| v.save().map(|_| r).map_err(|e| e.to_string()));
    if result.is_err() {
        (
            v.store.profiles,
            v.store.known_hosts,
            v.store.keys,
            v.store.history,
            v.store.transfers,
            v.store.logins,
        ) = before;
        for (key, previous) in undo.into_iter().rev() {
            // The value being replaced is wiped as it drops.
            let _wiped = match previous {
                Some(p) => v.store.secrets.insert(key, p.to_string()),
                None => v.store.secrets.remove(&key),
            }
            .map(Zeroizing::new);
        }
    }
    result
}

/// Where a Profile's saved password is kept in `secrets`.
pub fn password_key(profile: &str) -> String {
    format!("password:{profile}")
}

#[tauri::command]
pub fn profiles_list(state: State<'_, VaultState>) -> CmdResult<Vec<Profile>> {
    let open = state.open.lock().unwrap();
    Ok(open
        .as_ref()
        .ok_or("Unlock the Vault first")?
        .store
        .profiles
        .clone())
}

/// Insert or replace by id.
#[tauri::command]
pub fn profile_save(
    state: State<'_, VaultState>,
    transfers: State<'_, crate::transfer_cmd::Transfers>,
    profile: Profile,
) -> CmdResult<()> {
    let id = profile.id.clone();
    if save_profile(&state, profile)? {
        transfers.cancel_profile(&id);
    }
    Ok(())
}

/// True when an existing Profile now points at another server.
fn save_profile(state: &VaultState, profile: Profile) -> CmdResult<bool> {
    Ok(!save_profiles(state, vec![profile])?.is_empty())
}

/// Insert or replace each by id, all or none (bulk edit, M6-08).
#[tauri::command]
pub fn profiles_save(
    state: State<'_, VaultState>,
    transfers: State<'_, crate::transfer_cmd::Transfers>,
    profiles: Vec<Profile>,
) -> CmdResult<()> {
    for id in save_profiles(&state, profiles)? {
        transfers.cancel_profile(&id);
    }
    Ok(())
}

/// The ids of existing Profiles that now point at another server.
fn save_profiles(state: &VaultState, list: Vec<Profile>) -> CmdResult<Vec<String>> {
    if list.len() > 10_000 {
        return Err("Too many Profiles at once".into());
    }
    for p in &list {
        p.validate().map_err(|e| e.to_string())?;
    }
    edit_vault(state, |e| {
        let mut moved = Vec::new();
        for mut profile in list {
            if let Some(id) = &profile.login_id {
                let l = e
                    .logins
                    .iter()
                    .find(|l| &l.id == id)
                    .ok_or("That Login is no longer in the Vault")?;
                profile = profile.with_login(l);
            }
            if put(e, profile.clone())? {
                moved.push(profile.id);
            }
        }
        check_chains(e)?;
        Ok(moved)
    })
}

/// Insert or replace one Profile by id; true when an existing one now points at another
/// server. What belonged to the old destination goes with it.
fn put(e: &mut Edit, mut profile: Profile) -> CmdResult<bool> {
    if let Some(k) = &profile.key
        && !e.keys.iter().any(|x| &x.id == k)
    {
        return Err("That key is no longer in the Vault".into());
    }
    let mut moved = false;
    match e.profiles.iter_mut().find(|p| p.id == profile.id) {
        Some(p) => {
            // Consent to an unencrypted protocol was given for that protocol and server only.
            if (p.protocol, &p.host, p.port) != (profile.protocol, &profile.host, profile.port) {
                profile.plain_ok = false;
            }
            // A saved password belongs to one destination and one protocol: never send it
            // to a new one, nor in the clear where it was encrypted (FTPS to FTP).
            if (p.protocol, &p.host, p.port, &p.user)
                != (profile.protocol, &profile.host, profile.port, &profile.user)
            {
                moved = true;
                e.secrets.remove(&password_key(&profile.id));
                // Nor resume a kept Transfer against another server.
                e.transfers
                    .retain(|t| t.profile.as_deref() != Some(profile.id.as_str()));
            }
            // A proxy password goes only to the proxy and user it was saved for.
            if p.route != profile.route
                && let Some(k) = p.route.password_key(&p.id)
            {
                e.secrets.remove(&k);
            }
            *p = profile;
        }
        None => e.profiles.push(profile),
    }
    Ok(moved)
}

/// One change can close a loop or lengthen chains through it: check every chain. A failure
/// puts the Profiles back (edit_vault).
fn check_chains(e: &Edit) -> CmdResult<()> {
    for p in e.profiles.iter() {
        profile::chain(e.profiles, &p.id).map_err(|err| {
            let m = crate::ssh_cmd::reason(err);
            let mut c = m.chars();
            c.next()
                .map(|f| f.to_uppercase().chain(c).collect())
                .unwrap_or(m)
        })?;
    }
    Ok(())
}

#[tauri::command]
pub fn logins_list(state: State<'_, VaultState>) -> CmdResult<Vec<SharedLogin>> {
    let open = state.open.lock().unwrap();
    Ok(open
        .as_ref()
        .ok_or("Unlock the Vault first")?
        .store
        .logins
        .clone())
}

/// Replace the Logins and copy each into the Profiles that use it. A Profile whose Login is
/// gone keeps the fields it had and uses them as its own.
#[tauri::command]
pub fn logins_save(
    state: State<'_, VaultState>,
    transfers: State<'_, crate::transfer_cmd::Transfers>,
    logins: Vec<SharedLogin>,
) -> CmdResult<()> {
    for id in save_logins(&state, logins)? {
        transfers.cancel_profile(&id);
    }
    Ok(())
}

fn save_logins(state: &VaultState, all: Vec<SharedLogin>) -> CmdResult<Vec<String>> {
    terminax_core::profile::validate_logins(&all).map_err(|e| e.to_string())?;
    edit_vault(state, |e| {
        if *e.logins == all {
            return Ok(Vec::new());
        }
        *e.logins = all;
        let mut moved = Vec::new();
        let using: Vec<Profile> = e
            .profiles
            .iter()
            .filter(|p| p.login_id.is_some())
            .cloned()
            .collect();
        for p in using {
            let next = match e.logins.iter().find(|l| Some(&l.id) == p.login_id.as_ref()) {
                Some(l) => p.with_login(l),
                None => Profile {
                    login_id: None,
                    ..p.clone()
                },
            };
            if next != p && put(e, next)? {
                moved.push(p.id);
            }
        }
        Ok(moved)
    })
}

/// "Don't ask again" on the plaintext warning: sets only that flag, and only while the stored
/// Profile still has the protocol and address the warning showed.
#[tauri::command]
pub fn profile_set_plain_ok(
    state: State<'_, VaultState>,
    id: String,
    protocol: terminax_core::profile::Protocol,
    host: String,
    port: u16,
) -> CmdResult<()> {
    set_plain_ok(&state, &id, protocol, &host, port)
}

fn set_plain_ok(
    state: &VaultState,
    id: &str,
    protocol: terminax_core::profile::Protocol,
    host: &str,
    port: u16,
) -> CmdResult<()> {
    edit_vault(state, |e| {
        match e.profiles.iter_mut().find(|p| p.id == id) {
            Some(p) if (p.protocol, p.host.as_str(), p.port) == (protocol, host, port) => {
                p.plain_ok = true;
                Ok(())
            }
            _ => Err("This Profile changed since the warning was shown".into()),
        }
    })
}

/// Profiles that used it as their Jump Host connect directly afterwards.
#[tauri::command]
pub fn profile_delete(
    state: State<'_, VaultState>,
    transfers: State<'_, crate::transfer_cmd::Transfers>,
    id: String,
) -> CmdResult<()> {
    transfers.cancel_profile(&id);
    edit_vault(&state, |e| {
        if let Some(k) = e
            .profiles
            .iter()
            .find(|p| p.id == id)
            .and_then(|p| p.route.password_key(&p.id))
        {
            e.secrets.remove(&k);
        }
        e.profiles.retain(|p| p.id != id);
        for p in e
            .profiles
            .iter_mut()
            .filter(|p| p.jump.as_deref() == Some(id.as_str()))
        {
            p.jump = None;
        }
        e.secrets.remove(&password_key(&id));
        e.history.retain(|h| h != &id);
        e.transfers
            .retain(|t| t.profile.as_deref() != Some(id.as_str()));
        Ok(())
    })
}

/// The layout saved for restoring (ADR 0016), or `None`.
#[tauri::command]
pub fn workspace_load(state: State<'_, VaultState>) -> CmdResult<Option<Workspace>> {
    let open = state.open.lock().unwrap();
    Ok(open
        .as_ref()
        .ok_or("Unlock the Vault first")?
        .store
        .workspace
        .clone())
}

#[tauri::command]
pub fn workspace_save(state: State<'_, VaultState>, workspace: Option<Workspace>) -> CmdResult<()> {
    save_workspace(&state, workspace)
}

/// Keep `w` (`None` clears it). The same layout again writes nothing, so opening a Burner Pane,
/// which the UI leaves out, never changes the Vault file.
fn save_workspace(state: &VaultState, w: Option<Workspace>) -> CmdResult<()> {
    if let Some(w) = &w {
        w.validate().map_err(|e| e.to_string())?;
    }
    let mut open = state.open.lock().unwrap();
    if state.changing.load(Ordering::SeqCst) {
        return Err("The master password is being changed; try again in a moment".into());
    }
    let v = open.as_mut().ok_or("Unlock the Vault first")?;
    if v.store.workspace == w {
        return Ok(());
    }
    let before = std::mem::replace(&mut v.store.workspace, w);
    v.save().map_err(|e| {
        v.store.workspace = before;
        e.to_string()
    })
}

#[tauri::command]
pub fn snippets_list(state: State<'_, VaultState>) -> CmdResult<Vec<Snippet>> {
    let open = state.open.lock().unwrap();
    Ok(open
        .as_ref()
        .ok_or("Unlock the Vault first")?
        .store
        .snippets
        .clone())
}

/// Replace every Snippet at once (the list is small, and the UI edits it as a whole).
#[tauri::command]
pub fn snippets_save(state: State<'_, VaultState>, snippets: Vec<Snippet>) -> CmdResult<()> {
    save_snippets(&state, snippets)
}

fn save_snippets(state: &VaultState, all: Vec<Snippet>) -> CmdResult<()> {
    terminax_core::snippet::validate(&all).map_err(|e| e.to_string())?;
    let mut open = state.open.lock().unwrap();
    if state.changing.load(Ordering::SeqCst) {
        return Err("The master password is being changed; try again in a moment".into());
    }
    let v = open.as_mut().ok_or("Unlock the Vault first")?;
    if v.store.snippets == all {
        return Ok(());
    }
    let before = std::mem::replace(&mut v.store.snippets, all);
    v.save().map_err(|e| {
        v.store.snippets = before;
        e.to_string()
    })
}

#[tauri::command]
pub fn rules_list(state: State<'_, VaultState>) -> CmdResult<Rules> {
    let open = state.open.lock().unwrap();
    Ok(open
        .as_ref()
        .ok_or("Unlock the Vault first")?
        .store
        .rules
        .clone())
}

/// Replace the highlight rules and triggers at once.
#[tauri::command]
pub fn rules_save(state: State<'_, VaultState>, rules: Rules) -> CmdResult<()> {
    save_rules(&state, rules)
}

fn save_rules(state: &VaultState, mut all: Rules) -> CmdResult<()> {
    terminax_core::highlight::validate(&all).map_err(|e| e.to_string())?;
    let mut open = state.open.lock().unwrap();
    if state.changing.load(Ordering::SeqCst) {
        return Err("The master password is being changed; try again in a moment".into());
    }
    let v = open.as_mut().ok_or("Unlock the Vault first")?;
    terminax_core::highlight::revoke_changed(&mut all, &v.store.rules);
    if v.store.rules == all {
        return Ok(());
    }
    let before = std::mem::replace(&mut v.store.rules, all);
    v.save().map_err(|e| {
        v.store.rules = before;
        e.to_string()
    })
}

/// How many Profiles the history remembers.
const HISTORY: usize = 50;

/// Profile ids connected to, most recent first.
#[tauri::command]
pub fn recent_profiles(state: State<'_, VaultState>) -> CmdResult<Vec<String>> {
    let open = state.open.lock().unwrap();
    let store = &open.as_ref().ok_or("Unlock the Vault first")?.store;
    Ok(store
        .history
        .iter()
        .filter(|h| store.profiles.iter().any(|p| &p.id == *h))
        .cloned()
        .collect())
}

/// Put `id` first in the history.
pub fn remember_connection(state: &VaultState, id: &str) -> CmdResult<()> {
    edit_vault(state, |e| {
        e.history.retain(|h| h != id);
        e.history.insert(0, id.to_owned());
        e.history.truncate(HISTORY);
        Ok(())
    })
}

/// Store a secret (a password, a passphrase) under `key` and save, if `still_valid` holds for
/// the store at that moment (checked under the lock).
pub fn save_secret(
    state: &VaultState,
    key: String,
    value: &str,
    still_valid: impl FnOnce(&Edit) -> bool,
) -> CmdResult<()> {
    edit_vault(state, |e| {
        if !still_valid(e) {
            return Err("The Profile changed meanwhile".into());
        }
        e.secrets.set(key, value);
        Ok(())
    })
}

#[tauri::command]
pub fn keys_list(state: State<'_, VaultState>) -> CmdResult<Vec<KeyEntry>> {
    let open = state.open.lock().unwrap();
    Ok(open
        .as_ref()
        .ok_or("Unlock the Vault first")?
        .store
        .keys
        .clone())
}

pub(crate) fn new_key_id() -> CmdResult<String> {
    let mut b = [0u8; 12];
    getrandom::fill(&mut b).map_err(|e| e.to_string())?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// Private keys are a few KiB; anything far larger is not one.
const MAX_KEY_TEXT: usize = 64 * 1024;

/// Keep a private key's text in the Vault.
#[tauri::command]
pub fn key_import(state: State<'_, VaultState>, name: String, text: String) -> CmdResult<KeyEntry> {
    let text = Zeroizing::new(text);
    if text.len() > MAX_KEY_TEXT {
        return Err("That file is too large to be a private key".into());
    }
    let entry = keys::describe(&new_key_id()?, &name, &text, None).map_err(|e| e.to_string())?;
    add_key(&state, entry, Some(&text))
}

/// Remember where a key file is; it is read each time a Session needs it.
#[tauri::command]
pub fn key_add_file(
    state: State<'_, VaultState>,
    name: String,
    path: String,
) -> CmdResult<KeyEntry> {
    let entry = keys::describe(&new_key_id()?, &name, &read_key_file(&path)?, Some(path))
        .map_err(|e| e.to_string())?;
    add_key(&state, entry, None)
}

pub fn read_key_file(path: &str) -> CmdResult<Zeroizing<String>> {
    let p = std::path::Path::new(path);
    if !p.is_absolute() {
        return Err("Use the full path to the key file".into());
    }
    let meta = std::fs::metadata(p).map_err(|e| format!("Cannot read {path}: {e}"))?;
    if !meta.is_file() || meta.len() > MAX_KEY_TEXT as u64 {
        return Err(format!("{path} is not a private key file"));
    }
    std::fs::read_to_string(p)
        .map(Zeroizing::new)
        .map_err(|e| format!("Cannot read {path}: {e}"))
}

/// A new Ed25519 key, kept in the Vault.
#[tauri::command]
pub fn key_generate(state: State<'_, VaultState>, name: String) -> CmdResult<KeyEntry> {
    let text = keys::generate(name.trim()).map_err(|e| e.to_string())?;
    let entry = keys::describe(&new_key_id()?, &name, &text, None).map_err(|e| e.to_string())?;
    add_key(&state, entry, Some(&text))
}

fn add_key(state: &VaultState, entry: KeyEntry, text: Option<&str>) -> CmdResult<KeyEntry> {
    edit_vault(state, |e| {
        if e.keys.iter().any(|k| k.public == entry.public) {
            return Err("This key is already in the Vault".into());
        }
        if let Some(t) = text {
            e.secrets.set(keys::secret_name(&entry.id), t);
        }
        e.keys.push(entry.clone());
        Ok(entry)
    })
}

/// Profiles that used it no longer have a key; its saved passphrase goes too.
#[tauri::command]
pub fn key_delete(state: State<'_, VaultState>, id: String) -> CmdResult<()> {
    delete_key(&state, &id)
}

fn delete_key(state: &VaultState, id: &str) -> CmdResult<()> {
    edit_vault(state, |e| {
        e.keys.retain(|k| k.id != id);
        for p in e
            .profiles
            .iter_mut()
            .filter(|p| p.key.as_deref() == Some(id))
        {
            p.key = None;
        }
        e.secrets.remove(&keys::secret_name(id));
        e.secrets.remove(&keys::passphrase_name(id));
        Ok(())
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use terminax_core::vault::KdfParams;

    pub(crate) fn unlocked(name: &str) -> VaultState {
        let dir = std::env::temp_dir().join(format!("terminax-cmd-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let fast = KdfParams {
            m_kib: 64,
            t: 1,
            p: 1,
        };
        let state = VaultState::default();
        *state.open.lock().unwrap() =
            Some(Vault::create_with(&dir.join("vault.bin"), "pw", fast).unwrap());
        state
    }

    #[test]
    fn snippets_save_validate_and_skip_unchanged_lists() {
        let state = unlocked("snippets");
        let file = std::env::temp_dir()
            .join(format!("terminax-cmd-{}-snippets", std::process::id()))
            .join("vault.bin");
        let one: Vec<Snippet> = serde_json::from_value(serde_json::json!([
            {"id": "a", "name": "Disk", "body": "df -h {{path:/}}", "run": true}
        ]))
        .unwrap();
        save_snippets(&state, one.clone()).unwrap();
        let saved = std::fs::read(&file).unwrap();
        save_snippets(&state, one.clone()).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), saved, "not rewritten");
        let mut bad = one.clone();
        bad.push(one[0].clone());
        assert!(save_snippets(&state, bad).is_err(), "repeated ids");
        let open = state.open.lock().unwrap();
        assert_eq!(open.as_ref().unwrap().store.snippets, one);
    }

    #[test]
    fn rules_save_validate_and_skip_unchanged() {
        let state = unlocked("rules");
        let file = std::env::temp_dir()
            .join(format!("terminax-cmd-{}-rules", std::process::id()))
            .join("vault.bin");
        let one: Rules = serde_json::from_value(serde_json::json!({
            "highlights": [{"id": "a", "pattern": "error", "color": "#ff5555"}]
        }))
        .unwrap();
        save_rules(&state, one.clone()).unwrap();
        let saved = std::fs::read(&file).unwrap();
        save_rules(&state, one.clone()).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), saved, "not rewritten");
        let mut bad = one.clone();
        bad.highlights[0].color = "red".into();
        assert!(save_rules(&state, bad).is_err());
        let open = state.open.lock().unwrap();
        assert_eq!(open.as_ref().unwrap().store.rules, one);
    }

    #[test]
    fn the_same_workspace_again_writes_nothing() {
        let state = unlocked("workspace-same");
        let file = std::env::temp_dir()
            .join(format!(
                "terminax-cmd-{}-workspace-same",
                std::process::id()
            ))
            .join("vault.bin");
        let w: Workspace = serde_json::from_value(serde_json::json!({
            "tabs": [{"layout": {"type": "pane", "id": "a"}, "activePane": "a"}],
            "activeTab": 0,
        }))
        .unwrap();
        save_workspace(&state, Some(w.clone())).unwrap();
        let saved = std::fs::read(&file).unwrap();
        save_workspace(&state, Some(w)).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), saved, "not rewritten");
        save_workspace(&state, None).unwrap();
        assert!(
            state
                .open
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .store
                .workspace
                .is_none()
        );
        let bad: Workspace = serde_json::from_value(serde_json::json!({
            "tabs": [{"layout": {"type": "pane", "id": "a"}, "activePane": "gone"}],
            "activeTab": 0,
        }))
        .unwrap();
        assert!(save_workspace(&state, Some(bad)).is_err());
    }

    fn secrets(s: &VaultState) -> BTreeMap<String, String> {
        s.open
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .store
            .secrets
            .clone()
    }

    #[test]
    fn a_failed_edit_leaves_nothing_behind() {
        let s = unlocked("undo");
        edit_vault(&s, |e| {
            e.secrets.set("a".into(), "1");
            e.secrets.set("b".into(), "2");
            Ok(())
        })
        .unwrap();
        let r: CmdResult<()> = edit_vault(&s, |e| {
            e.secrets.set("a".into(), "changed");
            e.secrets.remove("b");
            e.secrets.set("c".into(), "new");
            e.known_hosts.push(KnownHost {
                host: "h".into(),
                port: 22,
                key: "k".into(),
            });
            Err("refused".into())
        });
        assert!(r.is_err());
        let want: BTreeMap<_, _> =
            [("a".to_string(), "1".to_string()), ("b".into(), "2".into())].into();
        assert_eq!(secrets(&s), want);
        assert!(
            s.open
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .store
                .known_hosts
                .is_empty()
        );
    }

    #[test]
    fn deleting_a_key_clears_it_everywhere() {
        let s = unlocked("keydel");
        let text = keys::generate("t").unwrap();
        let entry = keys::describe("k1", "t", &text, None).unwrap();
        add_key(&s, entry, Some(&text)).unwrap();
        edit_vault(&s, |e| {
            e.secrets.set(keys::passphrase_name("k1"), "pp");
            Ok(())
        })
        .unwrap();
        assert!(
            add_key(
                &s,
                keys::describe("k2", "dup", &text, None).unwrap(),
                Some(&text)
            )
            .is_err(),
            "same key twice"
        );
        let mut p = terminax_core::profile::Profile {
            key: Some("k1".into()),
            ..serde_json::from_value(serde_json::json!({"id":"p1","name":"n","host":"h","port":22,"user":"u","logins":["key"]})).unwrap()
        };
        edit_vault(&s, |e| {
            e.profiles.push(p.clone());
            Ok(())
        })
        .unwrap();
        delete_key(&s, "k1").unwrap();
        p.key = None;
        let open = s.open.lock().unwrap();
        let store = &open.as_ref().unwrap().store;
        assert!(store.keys.is_empty() && store.secrets.is_empty());
        assert_eq!(store.profiles[0].key, None);
        drop(open);
        assert!(secrets(&s).is_empty());
    }

    fn profile(id: &str, jump: Option<&str>) -> Profile {
        serde_json::from_value(serde_json::json!({
            "id": id, "name": id.to_uppercase(), "host": "h", "port": 22, "user": "u",
            "logins": ["password"], "jump": jump,
        }))
        .unwrap()
    }

    #[test]
    fn a_login_is_copied_into_its_profiles_and_its_removal_leaves_their_fields() {
        use terminax_core::profile::Login;
        let s = unlocked("logins");
        let ops = |user: &str| SharedLogin {
            id: "ops".into(),
            name: "Ops".into(),
            user: user.into(),
            logins: vec![Login::Agent, Login::Password],
            key: None,
        };
        save_logins(&s, vec![ops("deploy")]).unwrap();
        let a = Profile {
            login_id: Some("ops".into()),
            ..profile("a", None)
        };
        let b = Profile {
            login_id: Some("ops".into()),
            ..profile("b", None)
        };
        let c = profile("c", None);
        save_profiles(&s, vec![a, b, c.clone()]).unwrap();
        let store = |s: &VaultState| s.open.lock().unwrap().as_ref().unwrap().store.clone();
        let st = store(&s);
        assert!(
            st.profiles[..2]
                .iter()
                .all(|p| p.user == "deploy" && p.logins == [Login::Agent, Login::Password])
        );
        assert_eq!(
            st.profiles[2], c,
            "a Profile with its own fields is untouched"
        );

        // A new user moves the Profiles: their saved passwords go, as for an edit.
        edit_vault(&s, |e| {
            e.secrets.set(password_key("a"), "pw");
            Ok(())
        })
        .unwrap();
        assert_eq!(save_logins(&s, vec![ops("root")]).unwrap(), ["a", "b"]);
        let st = store(&s);
        assert!(st.profiles[..2].iter().all(|p| p.user == "root"));
        assert!(!st.secrets.contains_key(&password_key("a")));

        // Deleted: each keeps the fields it had, as its own.
        save_logins(&s, vec![]).unwrap();
        let st = store(&s);
        assert!(
            st.profiles[..2]
                .iter()
                .all(|p| p.user == "root" && p.login_id.is_none())
        );
        assert!(st.logins.is_empty());

        // A Profile cannot name a Login that is not there, nor can a non-SSH one use one.
        let ghost = Profile {
            login_id: Some("ops".into()),
            ..profile("d", None)
        };
        assert!(save_profiles(&s, vec![ghost]).is_err());
        assert!(
            save_logins(
                &s,
                vec![SharedLogin {
                    logins: vec![Login::Anonymous],
                    ..ops("x")
                }]
            )
            .is_err()
        );
    }

    #[test]
    fn bulk_saves_are_all_or_none() {
        let s = unlocked("bulk");
        save_profiles(&s, vec![profile("a", None)]).unwrap();
        let loop_ = vec![profile("a", Some("b")), profile("b", Some("a"))];
        assert!(save_profiles(&s, loop_).is_err());
        let st = s.open.lock().unwrap().as_ref().unwrap().store.clone();
        assert_eq!(
            st.profiles,
            [profile("a", None)],
            "nothing of a failed batch is kept"
        );
    }

    #[test]
    fn a_saved_password_never_follows_a_profile_to_another_protocol() {
        let s = unlocked("proto");
        let mut p = profile("a", None);
        p.protocol = terminax_core::profile::Protocol::FtpsExplicit;
        p.port = 21;
        for next in [
            terminax_core::profile::Protocol::Ftp,
            terminax_core::profile::Protocol::Ssh,
        ] {
            save_profile(&s, p.clone()).unwrap();
            edit_vault(&s, |e| {
                e.secrets.set(password_key("a"), "pw");
                Ok(())
            })
            .unwrap();
            let moved = Profile {
                protocol: next,
                ..p.clone()
            };
            assert!(
                save_profile(&s, moved).unwrap(),
                "{next:?} counts as a move"
            );
            assert!(!secrets(&s).contains_key(&password_key("a")), "{next:?}");
        }
    }

    #[test]
    fn plain_ok_is_set_only_for_what_was_shown() {
        use terminax_core::profile::Protocol;
        let s = unlocked("plain");
        let mut p = profile("t", None);
        p.protocol = Protocol::Telnet;
        p.logins.clear();
        p.port = 23;
        save_profile(&s, p).unwrap();
        let ok =
            |s: &VaultState| s.open.lock().unwrap().as_ref().unwrap().store.profiles[0].plain_ok;
        assert!(set_plain_ok(&s, "t", Protocol::Telnet, "other", 23).is_err());
        assert!(set_plain_ok(&s, "t", Protocol::Ftp, "h", 23).is_err());
        assert!(!ok(&s));
        set_plain_ok(&s, "t", Protocol::Telnet, "h", 23).unwrap();
        assert!(ok(&s));
        // An edit that keeps the server keeps the consent; one that moves it drops it.
        let mut same = s.open.lock().unwrap().as_ref().unwrap().store.profiles[0].clone();
        same.name = "renamed".into();
        save_profile(&s, same.clone()).unwrap();
        assert!(ok(&s));
        same.host = "elsewhere".into();
        save_profile(&s, same).unwrap();
        assert!(
            !ok(&s),
            "consent given for one server followed the Profile to another"
        );
    }

    #[test]
    fn a_jump_host_loop_is_refused_and_nothing_changes() {
        let s = unlocked("loop");
        save_profile(&s, profile("a", None)).unwrap();
        save_profile(&s, profile("b", Some("a"))).unwrap();
        let e = save_profile(&s, profile("a", Some("b"))).unwrap_err();
        assert_eq!(e, "These Jump Hosts form a loop: A → B → A");
        let open = s.open.lock().unwrap();
        let a = &open.as_ref().unwrap().store.profiles[0];
        assert_eq!(a.jump, None, "the refused edit was undone");
        drop(open);
        assert!(
            save_profile(&s, profile("c", Some("gone")))
                .unwrap_err()
                .contains("no longer exists")
        );
    }

    #[test]
    fn history_keeps_the_latest_first_and_forgets_deleted_profiles() {
        let s = unlocked("history");
        for id in ["a", "b"] {
            save_profile(&s, profile(id, None)).unwrap();
        }
        for id in ["a", "b", "a"] {
            remember_connection(&s, id).unwrap();
        }
        let history = |s: &VaultState| {
            s.open
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .store
                .history
                .clone()
        };
        assert_eq!(history(&s), ["a", "b"]);
        edit_vault(&s, |e| {
            e.history.retain(|h| h != "a");
            Err::<(), _>("refused".into())
        })
        .unwrap_err();
        assert_eq!(
            history(&s),
            ["a", "b"],
            "a failed edit puts the history back"
        );
        for i in 0..60 {
            remember_connection(&s, &format!("x{i}")).unwrap();
        }
        assert_eq!(history(&s).len(), HISTORY);
        assert_eq!(history(&s)[0], "x59");
    }
}
