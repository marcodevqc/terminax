//! Vault commands. Argon2 takes ~0.2-1 s, so every unlock runs on a blocking thread.

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Manager, State};
use terminax_core::Error;
use terminax_core::profile::Profile;
use terminax_core::vault::{Store, Vault};
use zeroize::Zeroizing;

type CmdResult<T> = Result<T, String>;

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
pub fn vault_lock(state: State<'_, VaultState>) {
    let mut open = state.open.lock().unwrap();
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

/// Change one field of the unlocked store and save. A failed save puts the field back, so
/// memory never holds changes the file does not. Not for `secrets`: the snapshot would copy them.
pub fn edit_field<T: Clone>(
    state: &VaultState,
    field: fn(&mut Store) -> &mut T,
    f: impl FnOnce(&mut T) -> CmdResult<()>,
) -> CmdResult<()> {
    let mut open = state.open.lock().unwrap();
    // Checked under the lock: the password change sets it before taking its copy of the store.
    if state.changing.load(Ordering::SeqCst) {
        return Err("The master password is being changed; try again in a moment".into());
    }
    let v = open.as_mut().ok_or("Unlock the Vault first")?;
    let before = field(&mut v.store).clone();
    f(field(&mut v.store))?;
    if let Err(e) = v.save() {
        *field(&mut v.store) = before;
        return Err(e.to_string());
    }
    Ok(())
}

/// Where a Profile's saved password is kept in `secrets`.
pub fn password_key(profile: &str) -> String {
    format!("password:{profile}")
}

/// Like [`edit_field`] for Profiles; `f` returns the id of a Profile whose saved password must
/// go in the same save (it was deleted, or now points at another host, port or user).
fn edit_profiles(
    state: &VaultState,
    f: impl FnOnce(&mut Vec<Profile>) -> CmdResult<Option<String>>,
) -> CmdResult<()> {
    let mut open = state.open.lock().unwrap();
    if state.changing.load(Ordering::SeqCst) {
        return Err("The master password is being changed; try again in a moment".into());
    }
    let v = open.as_mut().ok_or("Unlock the Vault first")?;
    let before = v.store.profiles.clone();
    let forget = f(&mut v.store.profiles)?.map(|id| password_key(&id));
    let dropped = forget
        .as_ref()
        .and_then(|k| v.store.secrets.remove(k))
        .map(Zeroizing::new);
    if let Err(e) = v.save() {
        v.store.profiles = before;
        if let (Some(k), Some(pw)) = (forget, dropped) {
            v.store.secrets.insert(k, pw.to_string());
        }
        return Err(e.to_string());
    }
    Ok(())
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
pub fn profile_save(state: State<'_, VaultState>, profile: Profile) -> CmdResult<()> {
    profile.validate().map_err(|e| e.to_string())?;
    edit_profiles(&state, |all| {
        if let Some(j) = &profile.jump
            && !all.iter().any(|p| &p.id == j)
        {
            return Err("The Jump Host Profile no longer exists".into());
        }
        // A saved password belongs to one destination: never send it to a new one.
        let mut forget = None;
        match all.iter_mut().find(|p| p.id == profile.id) {
            Some(p) => {
                if (&p.host, p.port, &p.user) != (&profile.host, profile.port, &profile.user) {
                    forget = Some(profile.id.clone());
                }
                *p = profile;
            }
            None => all.push(profile),
        }
        Ok(forget)
    })
}

/// Profiles that used it as their Jump Host connect directly afterwards.
#[tauri::command]
pub fn profile_delete(state: State<'_, VaultState>, id: String) -> CmdResult<()> {
    edit_profiles(&state, |all| {
        all.retain(|p| p.id != id);
        for p in all
            .iter_mut()
            .filter(|p| p.jump.as_deref() == Some(id.as_str()))
        {
            p.jump = None;
        }
        Ok(Some(id))
    })
}

/// Store a secret (a password, a passphrase) under `key` and save, if `still_valid` holds for
/// the store at that moment (checked under the lock).
pub fn save_secret(
    state: &VaultState,
    key: String,
    value: &str,
    still_valid: impl FnOnce(&Store) -> bool,
) -> CmdResult<()> {
    let mut open = state.open.lock().unwrap();
    if state.changing.load(Ordering::SeqCst) {
        return Err("The master password is being changed; try again in a moment".into());
    }
    let v = open.as_mut().ok_or("Unlock the Vault first")?;
    if !still_valid(&v.store) {
        return Err("The Profile changed meanwhile".into());
    }
    let old = v
        .store
        .secrets
        .insert(key.clone(), value.to_owned())
        .map(Zeroizing::new);
    if let Err(e) = v.save() {
        // Put the previous value back; the one just added is wiped as it drops.
        let _undone = match old {
            Some(o) => v.store.secrets.insert(key, o.to_string()),
            None => v.store.secrets.remove(&key),
        }
        .map(Zeroizing::new);
        return Err(e.to_string());
    }
    Ok(())
}
