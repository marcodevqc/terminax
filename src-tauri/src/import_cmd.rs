//! Importing another tool's sessions (M4-06): a preview of the plan, then one Vault edit that
//! saves all of it or nothing. The plan applied is the one kept here at preview time, never one
//! the UI sends back; the UI only picks which entries and keys to take.

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::State;
use terminax_core::import::{self, MAX_FILE, Plan, moba, putty, ssh_config};
use terminax_core::keys::{self, KeyEntry, Unlock};
use terminax_core::profile;
use zeroize::Zeroizing;

use crate::vault_cmd::{CmdResult, VaultState, edit_vault, new_key_id, read_key_file};

/// The plan last previewed and its token; a newer preview replaces it.
#[derive(Default)]
pub struct Imports(Mutex<(u64, Option<Plan>)>);

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Source {
    PuttyFile,
    /// Windows only: the sessions PuTTY keeps in this computer's registry.
    PuttyRegistry,
    SshConfig,
    Moba,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyFile {
    path: String,
    found: bool,
    /// A `.ppk`, converted to an OpenSSH key in the Vault.
    putty: bool,
    encrypted: bool,
    /// Why it cannot be read, when it cannot.
    problem: Option<String>,
}

#[derive(Serialize)]
pub struct Preview {
    token: u64,
    plan: Plan,
    keys: Vec<KeyFile>,
}

#[tauri::command]
pub async fn import_preview(
    vault: State<'_, VaultState>,
    imports: State<'_, Imports>,
    source: Source,
    path: Option<String>,
) -> CmdResult<Preview> {
    let existing = vault
        .open
        .lock()
        .unwrap()
        .as_ref()
        .ok_or("Unlock the Vault first")?
        .store
        .profiles
        .clone();
    let mut plan = read_plan(source, path)?;
    plan.mark_duplicates(&existing);
    let keys = plan.keys.iter().map(|p| key_file(p)).collect();
    let mut kept = imports.0.lock().unwrap();
    kept.0 += 1;
    kept.1 = Some(plan.clone());
    Ok(Preview {
        token: kept.0,
        plan,
        keys,
    })
}

/// A key the user takes along: into the Vault (the default), or used from its file.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyChoice {
    path: String,
    #[serde(default)]
    keep_file: bool,
    passphrase: Option<String>,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Summary {
    created: usize,
    skipped: usize,
    keys: usize,
    /// Folders the new Profiles went into.
    folders: Vec<String>,
}

/// Create the `selected` Profiles of the previewed plan, with the keys in `keys`; a key not
/// listed is left out, and its Profiles lose key login.
#[tauri::command]
pub fn import_apply(
    vault: State<'_, VaultState>,
    imports: State<'_, Imports>,
    token: u64,
    selected: Vec<usize>,
    keys: Vec<KeyChoice>,
) -> CmdResult<Summary> {
    let plan = match &*imports.0.lock().unwrap() {
        (t, Some(p)) if *t == token => p.clone(),
        _ => return Err("This preview is out of date: choose the file again".into()),
    };
    let summary = apply(&vault, &plan, &selected, &keys)?;
    let mut kept = imports.0.lock().unwrap();
    if kept.0 == token {
        kept.1 = None;
    }
    Ok(summary)
}

/// Every chosen key is read first, so a missing passphrase stops the import before the Vault
/// is touched; then keys and Profiles go in one edit, which puts everything back if any part
/// fails.
fn apply(
    vault: &VaultState,
    plan: &Plan,
    selected: &[usize],
    choices: &[KeyChoice],
) -> CmdResult<Summary> {
    let mut chosen: Vec<usize> = selected
        .iter()
        .copied()
        .filter(|&i| i < plan.profiles.len())
        .collect();
    // A Profile never loses its Jump Host: one not picked comes along, unless it is
    // already saved (then the saved one is used). Connecting directly instead could reach
    // another machine by the same name, and send it the password.
    let mut i = 0;
    while i < chosen.len() {
        if let Some(j) = plan.profiles[chosen[i]].jump
            && !chosen.contains(&j)
            && plan.profiles[j].duplicate.is_none()
        {
            chosen.push(j);
        }
        i += 1;
    }
    chosen.sort_unstable();
    chosen.dedup();
    let used = |path: &str| {
        chosen
            .iter()
            .any(|&i| plan.profiles[i].key_path.as_deref() == Some(path))
    };
    let mut read: Vec<(&str, KeyEntry, Option<Zeroizing<String>>)> = Vec::new();
    for c in choices {
        if !plan.keys.contains(&c.path) || !used(&c.path) || read.iter().any(|r| r.0 == c.path) {
            continue;
        }
        let (entry, text) = read_key(c)?;
        read.push((&c.path, entry, text));
    }
    let ids = chosen
        .iter()
        .map(|_| new_key_id())
        .collect::<CmdResult<Vec<_>>>()?;
    edit_vault(vault, |e| {
        let mut key_of = HashMap::new();
        let mut keys_added = 0;
        for (path, entry, text) in &read {
            // A key already in the Vault is used as it is.
            let id = match e.keys.iter().find(|k| k.public == entry.public) {
                Some(k) => k.id.clone(),
                None => {
                    if let Some(t) = text {
                        e.secrets.set(keys::secret_name(&entry.id), t);
                    }
                    e.keys.push(entry.clone());
                    keys_added += 1;
                    entry.id.clone()
                }
            };
            key_of.insert(*path, id);
        }
        let new_id = |i: usize| chosen.iter().position(|&c| c == i).map(|n| ids[n].clone());
        let mut folders: Vec<String> = Vec::new();
        for (n, &i) in chosen.iter().enumerate() {
            let p = &plan.profiles[i];
            // Its Jump Host: imported now, or the Profile it duplicates, which must still exist.
            let jump = match p.jump {
                None => None,
                Some(j) => Some(
                    new_id(j)
                        .or_else(|| {
                            plan.profiles[j]
                                .duplicate
                                .clone()
                                .filter(|d| e.profiles.iter().any(|q| &q.id == d))
                        })
                        .ok_or_else(|| {
                            format!(
                                "{}: its Jump Host {} is no longer saved; preview again",
                                p.name, plan.profiles[j].name
                            )
                        })?,
                ),
            };
            let key = p.key_path.as_deref().and_then(|k| key_of.get(k).cloned());
            let profile = p.to_profile(ids[n].clone(), key, jump);
            profile
                .validate()
                .map_err(|err| format!("{}: {}", p.name, crate::ssh_cmd::reason(err)))?;
            if !profile.folder.is_empty() && !folders.contains(&profile.folder) {
                folders.push(profile.folder.clone());
            }
            e.profiles.push(profile);
        }
        for id in &ids {
            profile::chain(e.profiles, id).map_err(crate::ssh_cmd::reason)?;
        }
        Ok(Summary {
            created: chosen.len(),
            skipped: plan.profiles.len() - chosen.len() + plan.skipped.len(),
            keys: keys_added,
            folders,
        })
    })
}

/// The key's entry and, for one held in the Vault, its OpenSSH text.
fn read_key(c: &KeyChoice) -> CmdResult<(KeyEntry, Option<Zeroizing<String>>)> {
    if !import::local(&c.path) {
        return Err(format!("{}: network paths are not read", c.path));
    }
    let text = read_key_file(&c.path)?;
    let name = Path::new(&c.path)
        .file_name()
        .map_or("Imported key".into(), |n| n.to_string_lossy().into_owned());
    let id = new_key_id()?;
    let describe = |text: &str, path: Option<String>| {
        keys::describe(&id, &name, text, path).map_err(|e| format!("{}: {e}", c.path))
    };
    if !is_ppk(&text) {
        return Ok(if c.keep_file {
            (describe(&text, Some(c.path.clone()))?, None)
        } else {
            (describe(&text, None)?, Some(text))
        });
    }
    if c.keep_file {
        return Err(format!(
            "{}: a PuTTY key is converted into the Vault; it cannot be used from its file",
            c.path
        ));
    }
    match keys::from_ppk(&text, c.passphrase.as_deref()).map_err(|e| format!("{}: {e}", c.path))? {
        Ok(open) => Ok((describe(&open, None)?, Some(open))),
        Err(Unlock::NeedPassphrase) => Err(format!("{} needs its passphrase", c.path)),
        Err(Unlock::WrongPassphrase) => Err(format!("The passphrase for {} is not right", c.path)),
    }
}

fn is_ppk(text: &str) -> bool {
    text.trim_start().starts_with("PuTTY-User-Key-File-")
}

/// What the preview shows about a key file: found, PuTTY or not, encrypted.
fn key_file(path: &str) -> KeyFile {
    let mut k = KeyFile {
        path: path.to_owned(),
        found: false,
        putty: false,
        encrypted: false,
        problem: None,
    };
    if !import::local(path) {
        k.problem = Some("network paths are not read".into());
        return k;
    }
    let text = match read_key_file(path) {
        Ok(t) => t,
        Err(e) => {
            k.problem = Some(e);
            return k;
        }
    };
    k.found = true;
    k.putty = is_ppk(&text);
    let state = if k.putty {
        keys::from_ppk(&text, None).map(|r| r.is_err())
    } else {
        keys::describe("k", "k", &text, None).map(|d| d.encrypted)
    };
    match state {
        Ok(encrypted) => k.encrypted = encrypted,
        Err(e) => k.problem = Some(e.to_string()),
    }
    k
}

fn read_plan(source: Source, path: Option<String>) -> CmdResult<Plan> {
    let chosen = || path.clone().ok_or("Choose a file to import");
    match source {
        Source::PuttyFile => putty::parse(&read_capped(&chosen()?)?),
        Source::Moba => moba::parse(&read_capped(&chosen()?)?),
        Source::PuttyRegistry => putty::parse(&putty_registry()?),
        Source::SshConfig => {
            let home = std::env::home_dir().ok_or("Terminax cannot find your home folder")?;
            let file = path.unwrap_or_else(|| {
                home.join(".ssh")
                    .join("config")
                    .to_string_lossy()
                    .into_owned()
            });
            let user = std::env::var("USER")
                .or_else(|_| std::env::var("USERNAME"))
                .unwrap_or_default();
            let env = ssh_config::Env {
                home: &home.to_string_lossy(),
                user: &user,
            };
            Ok(ssh_config::parse(
                &read_capped(&file)?,
                &env,
                &mut ssh_config::read_include,
            ))
        }
    }
}

/// A file the user picked, up to one byte past [`MAX_FILE`] (the parsers refuse it then).
fn read_capped(path: &str) -> CmdResult<Vec<u8>> {
    let f = std::fs::File::open(path).map_err(|e| format!("Cannot open {path}: {e}"))?;
    let mut data = Vec::new();
    f.take(MAX_FILE as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|e| format!("Cannot read {path}: {e}"))?;
    Ok(data)
}

#[cfg(windows)]
fn putty_registry() -> CmdResult<Vec<u8>> {
    let tmp = std::env::temp_dir().join(format!("terminax-putty-{}.reg", std::process::id()));
    let out = std::process::Command::new("reg")
        .args(["export", putty::REG_KEY])
        .arg(&tmp)
        .arg("/y")
        .output()
        .map_err(|e| format!("Cannot run reg: {e}"))?;
    let data = std::fs::read(&tmp);
    let _ = std::fs::remove_file(&tmp);
    if !out.status.success() {
        return Err("PuTTY has no saved sessions on this computer".into());
    }
    data.map_err(|e| e.to_string())
}

#[cfg(not(windows))]
fn putty_registry() -> CmdResult<Vec<u8>> {
    Err("PuTTY's registry is only on Windows: import a .reg file".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault_cmd::tests::unlocked;

    const PPK_ENC: &str =
        include_str!("../../crates/terminax-core/src/import/fixtures/id_ed25519_enc.ppk");

    fn store(s: &VaultState) -> (usize, usize, usize) {
        let open = s.open.lock().unwrap();
        let st = &open.as_ref().unwrap().store;
        (st.profiles.len(), st.keys.len(), st.secrets.len())
    }

    /// A plan whose "db" uses an encrypted PuTTY key and goes through "bastion".
    fn plan(dir: &Path) -> (Plan, String) {
        let key = dir.join("db.ppk");
        std::fs::write(&key, PPK_ENC).unwrap();
        let key = key.to_string_lossy().into_owned();
        let config = format!(
            "Host bastion\n HostName b.example.net\nHost db\n HostName db.internal\n \
             ProxyJump bastion\n IdentityFile {key}\nHost *\n User ops\nHost bad\n Port 0\n"
        );
        let env = ssh_config::Env {
            home: "/h",
            user: "u",
        };
        (
            ssh_config::parse(config.as_bytes(), &env, &mut |_, _| vec![]),
            key,
        )
    }

    #[test]
    fn a_failed_or_cancelled_import_leaves_the_vault_unchanged() {
        let s = unlocked("import");
        let dir = std::env::temp_dir().join(format!("terminax-import-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (plan, key) = plan(&dir);
        let all: Vec<usize> = (0..plan.profiles.len()).collect();
        let choice = |passphrase: Option<&str>| {
            vec![KeyChoice {
                path: key.clone(),
                keep_file: false,
                passphrase: passphrase.map(Into::into),
            }]
        };
        let before = store(&s);
        // Cancelling is not calling apply at all; failing at any step must look the same.
        assert!(
            apply(&s, &plan, &all, &choice(None))
                .unwrap_err()
                .contains("needs its passphrase")
        );
        assert!(
            apply(&s, &plan, &all, &choice(Some("no")))
                .unwrap_err()
                .contains("not right")
        );
        assert_eq!(store(&s), before);

        let done = apply(&s, &plan, &all, &choice(Some("123"))).unwrap();
        assert_eq!((done.created, done.keys), (plan.profiles.len(), 1));
        let open = s.open.lock().unwrap();
        let st = &open.as_ref().unwrap().store;
        let by = |n: &str| st.profiles.iter().find(|p| p.name == n).unwrap();
        let (db, bastion) = (by("db"), by("bastion"));
        assert_eq!(db.jump.as_deref(), Some(bastion.id.as_str()));
        assert_eq!(db.key.as_deref(), Some(st.keys[0].id.as_str()));
        assert!(
            st.secrets
                .get(&keys::secret_name(&st.keys[0].id))
                .unwrap()
                .contains("OPENSSH")
        );
        assert_eq!(bastion.key, None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn leaving_a_key_out_drops_key_login_and_jump_hosts_come_along() {
        let s = unlocked("import-nokey");
        let dir = std::env::temp_dir().join(format!("terminax-import2-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (plan, _) = plan(&dir);
        let db = plan.profiles.iter().position(|p| p.name == "db").unwrap();
        let done = apply(&s, &plan, &[db, db, 99], &[]).unwrap();
        assert_eq!(
            (done.created, done.keys),
            (2, 0),
            "its Jump Host comes along"
        );
        let open = s.open.lock().unwrap();
        let st = &open.as_ref().unwrap().store;
        let p = st.profiles.iter().find(|p| p.name == "db").unwrap();
        assert!(p.key.is_none() && !p.logins.contains(&terminax_core::profile::Login::Key));
        let bastion = st.profiles.iter().find(|p| p.name == "bastion").unwrap();
        assert_eq!(p.jump.as_deref(), Some(bastion.id.as_str()));
        drop(open);
        // A Jump Host that was already saved, then deleted before the import: refused.
        let mut stale = plan.clone();
        let b = stale
            .profiles
            .iter()
            .position(|p| p.name == "bastion")
            .unwrap();
        stale.profiles[b].duplicate = Some("deleted-meanwhile".into());
        let before = s
            .open
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .store
            .profiles
            .len();
        assert!(
            apply(&s, &stale, &[db], &[])
                .unwrap_err()
                .contains("no longer saved")
        );
        assert_eq!(
            s.open
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .store
                .profiles
                .len(),
            before
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn key_files_are_described_for_the_preview() {
        let dir = std::env::temp_dir().join(format!("terminax-import3-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (_, key) = plan(&dir);
        let k = key_file(&key);
        assert!(
            k.found && k.putty && k.encrypted && k.problem.is_none(),
            "{k:?}"
        );
        let missing = key_file("/nowhere/id");
        assert!(!missing.found && missing.problem.is_some());
        assert!(
            key_file(r"\\server\share\id")
                .problem
                .unwrap()
                .contains("network")
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
