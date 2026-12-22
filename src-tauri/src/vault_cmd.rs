//! Vault commands. Argon2 takes ~0.2-1 s, so every unlock runs on a blocking thread.

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Manager, State};
use terminax_core::Error;
use terminax_core::vault::Vault;
use zeroize::Zeroizing;

type CmdResult<T> = Result<T, String>;

#[derive(Default)]
pub struct VaultState {
    pub open: Mutex<Option<Vault>>,
    failures: AtomicU32,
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
    let path = vault_path(&app)?;
    let v = blocking(move || Vault::create(&path, &password)).await?;
    *state.open.lock().unwrap() = Some(v);
    Ok(())
}

#[tauri::command]
pub async fn vault_unlock(
    app: AppHandle,
    state: State<'_, VaultState>,
    password: String,
) -> CmdResult<()> {
    let password = Zeroizing::new(password);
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
            *state.open.lock().unwrap() = Some(v);
            Ok(())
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
    let path = vault_path(&app)?;
    match blocking(move || Vault::unlock_with_key(&path, &secret)).await {
        Ok(v) => {
            *state.open.lock().unwrap() = Some(v);
            Ok(true)
        }
        Err(_) => Ok(false),
    }
}

#[tauri::command]
pub fn vault_lock(state: State<'_, VaultState>) {
    // Dropping the Vault wipes its keys and contents.
    state.open.lock().unwrap().take();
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
    if state.open.lock().unwrap().is_none() {
        return Err("Unlock the Vault first".into());
    }
    // Proves the current password, then works on that fresh copy.
    let path = vault_path(&app)?;
    let mut v = blocking(move || Vault::unlock(&path, &current)).await?;
    v.store = state
        .open
        .lock()
        .unwrap()
        .as_ref()
        .map(|o| o.store.clone())
        .unwrap_or_default();
    let v = blocking(move || v.change_password(&new).map(|_| v)).await?;
    // The data key rotated: a stored keychain copy must follow, or be dropped.
    if let Some(k) = keychain().filter(|k| k.get_secret().is_ok())
        && k.set_secret(&v.data_key()).is_err()
    {
        let _ = k.delete_credential();
    }
    *state.open.lock().unwrap() = Some(v);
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
