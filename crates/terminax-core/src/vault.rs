//! The Vault: one encrypted file holding everything sensitive (ADR 0007).
//!
//! Layout of `vault.bin`, all integers little-endian:
//!
//! ```text
//! magic "TMXV" | version u16 | argon2 m_kib u32, t u32, p u32 | salt [16]
//! | wrap nonce [24] | wrapped data key [32 + 16 tag] | body nonce [24] | body ciphertext
//! ```
//!
//! The password key (Argon2id) only wraps a random data key; the data key seals the body.
//! Both seals use XChaCha20-Poly1305 with the header bytes before them as associated data,
//! so any edit to the header fails decryption instead of being trusted.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use zeroize::{Zeroize, Zeroizing};

use crate::fsutil::write_atomic;
use crate::{Error, Result};

const MAGIC: &[u8; 4] = b"TMXV";
pub const FORMAT_VERSION: u16 = 1;
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 24;
const KEY_LEN: usize = 32;
const TAG_LEN: usize = 16;
/// Bytes covered by the key wrap: magic, version, KDF parameters, salt.
const KDF_END: usize = 4 + 2 + 12 + SALT_LEN;
const WRAPPED_END: usize = KDF_END + NONCE_LEN + KEY_LEN + TAG_LEN;
const HEADER_LEN: usize = WRAPPED_END + NONCE_LEN;

/// Argon2id cost. A file can name any value inside the limits below; larger ones are refused
/// so a planted file cannot make unlock eat gigabytes or hang.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KdfParams {
    pub m_kib: u32,
    pub t: u32,
    pub p: u32,
}

impl Default for KdfParams {
    fn default() -> Self {
        Self {
            m_kib: 128 * 1024,
            t: 4,
            p: 4,
        }
    }
}

impl KdfParams {
    fn check(self) -> Result<Self> {
        let ok = (8..=1024 * 1024).contains(&self.m_kib)
            && (1..=16).contains(&self.t)
            && (1..=16).contains(&self.p)
            && self.m_kib >= 8 * self.p;
        ok.then_some(self)
            .ok_or_else(|| Error::VaultDamaged("key derivation settings out of range".into()))
    }

    fn derive(self, password: &str, salt: &[u8]) -> Result<Zeroizing<[u8; KEY_LEN]>> {
        let params = Params::new(self.m_kib, self.t, self.p, Some(KEY_LEN))
            .map_err(|e| Error::VaultDamaged(format!("key derivation settings: {e}")))?;
        let mut key = Zeroizing::new([0u8; KEY_LEN]);
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into(password.as_bytes(), salt, key.as_mut())
            .map_err(|e| Error::VaultDamaged(format!("key derivation: {e}")))?;
        Ok(key)
    }
}

/// Everything the Vault holds. New collections are added with `#[serde(default)]`, so
/// files written before they existed still open.
#[derive(Debug, Default, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Store {
    /// Passwords, passphrases and private keys, by id.
    pub secrets: BTreeMap<String, String>,
    pub profiles: Vec<crate::profile::Profile>,
    pub known_hosts: Vec<crate::ssh::KnownHost>,
    pub keys: Vec<crate::keys::KeyEntry>,
    pub history: Vec<String>,
    /// Transfers left unfinished when the app closed, to offer resuming them.
    pub transfers: Vec<crate::transfer::Transfer>,
    /// The layout to restore after unlock (ADR 0016); `None` when nothing was saved.
    pub workspace: Option<crate::workspace::Workspace>,
    pub snippets: Vec<crate::snippet::Snippet>,
    pub rules: crate::highlight::Rules,
    /// Logins shared by Profiles (M6-08).
    pub logins: Vec<crate::profile::SharedLogin>,
}

impl Store {
    fn wipe(&mut self) {
        for v in self.secrets.values_mut() {
            v.zeroize();
        }
        self.history.zeroize();
    }
}

/// An unlocked Vault. Dropping it is locking it: the keys are wiped from memory.
pub struct Vault {
    path: PathBuf,
    kdf: KdfParams,
    salt: [u8; SALT_LEN],
    /// Wrap nonce plus the data key sealed under the password key, as stored in the header.
    /// Kept as bytes so a keychain unlock (no password) can still save.
    wrapped: Vec<u8>,
    data_key: Zeroizing<[u8; KEY_LEN]>,
    pub store: Store,
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).map_err(|e| Error::Io(std::io::Error::other(e.to_string())))?;
    Ok(b)
}

/// From a slice, so no stray copy of the key is left on the stack.
fn cipher(key: &[u8; KEY_LEN]) -> XChaCha20Poly1305 {
    XChaCha20Poly1305::new_from_slice(key).expect("32-byte key")
}

fn seal(key: &[u8; KEY_LEN], nonce: &[u8; NONCE_LEN], aad: &[u8], msg: &[u8]) -> Result<Vec<u8>> {
    cipher(key)
        .encrypt(&XNonce::from(*nonce), Payload { msg, aad })
        .map_err(|_| Error::VaultDamaged("encryption failed".into()))
}

/// Decrypt; the plaintext is wiped when dropped.
fn open(key: &[u8; KEY_LEN], nonce: &[u8], aad: &[u8], msg: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    let nonce: [u8; NONCE_LEN] = nonce.try_into().ok()?;
    cipher(key)
        .decrypt(&XNonce::from(nonce), Payload { msg, aad })
        .ok()
        .map(Zeroizing::new)
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

fn kdf_header(kdf: KdfParams, salt: &[u8; SALT_LEN]) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER_LEN + 4096);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
    for v in [kdf.m_kib, kdf.t, kdf.p] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(salt);
    out
}

impl Vault {
    /// Create a new Vault file. Refuses to replace an existing one.
    pub fn create(path: &Path, password: &str) -> Result<Self> {
        Self::create_with(path, password, KdfParams::default())
    }

    pub fn create_with(path: &Path, password: &str, kdf: KdfParams) -> Result<Self> {
        if path.exists() {
            return Err(Error::Io(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "a Vault already exists here",
            )));
        }
        let mut vault = Self {
            path: path.to_path_buf(),
            kdf: kdf.check()?,
            salt: [0; SALT_LEN],
            wrapped: Vec::new(),
            data_key: Zeroizing::new(random()?),
            store: Store::default(),
        };
        vault.wrap(password)?;
        vault.save()?;
        Ok(vault)
    }

    pub fn unlock(path: &Path, password: &str) -> Result<Self> {
        let file = fs::read(path)?;
        let (kdf, salt) = Self::read_header(&file)?;
        let password_key = kdf.derive(password, &salt)?;
        // A wrong password and a damaged wrapped key look the same to AEAD; say both.
        let raw = open(
            &password_key,
            &file[KDF_END..KDF_END + NONCE_LEN],
            &file[..KDF_END],
            &file[KDF_END + NONCE_LEN..WRAPPED_END],
        )
        .ok_or(Error::WrongPassword)?;
        let key: [u8; KEY_LEN] = raw
            .as_slice()
            .try_into()
            .map_err(|_| Error::VaultDamaged("bad key length".into()))?;
        Self::open_body(path, &file, kdf, salt, Zeroizing::new(key))
    }

    /// Unlock with the data key alone (from the OS keychain). Fails with `WrongPassword`
    /// when the key no longer matches, so the caller can fall back to the password.
    pub fn unlock_with_key(path: &Path, key: &[u8]) -> Result<Self> {
        let file = fs::read(path)?;
        let (kdf, salt) = Self::read_header(&file)?;
        let key: [u8; KEY_LEN] = key.try_into().map_err(|_| Error::WrongPassword)?;
        let key = Zeroizing::new(key);
        let fits = open(
            &key,
            &file[WRAPPED_END..HEADER_LEN],
            &file[..HEADER_LEN],
            &file[HEADER_LEN..],
        );
        if fits.is_none() {
            return Err(Error::WrongPassword);
        }
        Self::open_body(path, &file, kdf, salt, key)
    }

    /// The data key, for the OS keychain. Treat it like the password.
    pub fn data_key(&self) -> Zeroizing<Vec<u8>> {
        Zeroizing::new(self.data_key.to_vec())
    }

    fn open_body(
        path: &Path,
        file: &[u8],
        kdf: KdfParams,
        salt: [u8; SALT_LEN],
        data_key: Zeroizing<[u8; KEY_LEN]>,
    ) -> Result<Self> {
        let body = open(
            &data_key,
            &file[WRAPPED_END..HEADER_LEN],
            &file[..HEADER_LEN],
            &file[HEADER_LEN..],
        )
        .ok_or_else(|| Error::VaultDamaged("the contents fail their integrity check".into()))?;
        let store = serde_json::from_slice(&body)
            .map_err(|e| Error::VaultDamaged(format!("unreadable contents: {e}")))?;
        Ok(Self {
            path: path.to_path_buf(),
            kdf,
            salt,
            wrapped: file[KDF_END..WRAPPED_END].to_vec(),
            data_key,
            store,
        })
    }

    fn read_header(file: &[u8]) -> Result<(KdfParams, [u8; SALT_LEN])> {
        if file.len() < 6 || &file[..4] != MAGIC {
            return Err(Error::VaultDamaged("not a Terminax Vault".into()));
        }
        let version = u16::from_le_bytes([file[4], file[5]]);
        if version > FORMAT_VERSION {
            return Err(Error::VaultNewer(version));
        }
        if version != FORMAT_VERSION || file.len() < HEADER_LEN + TAG_LEN {
            return Err(Error::VaultDamaged(
                "the file is truncated or malformed".into(),
            ));
        }
        let kdf = KdfParams {
            m_kib: u32_at(file, 6),
            t: u32_at(file, 10),
            p: u32_at(file, 14),
        }
        .check()?;
        Ok((kdf, file[18..KDF_END].try_into().unwrap()))
    }

    /// Seal the data key under a key derived from `password` with a fresh salt.
    fn wrap(&mut self, password: &str) -> Result<()> {
        let salt = random::<SALT_LEN>()?;
        let password_key = self.kdf.derive(password, &salt)?;
        let nonce = random::<NONCE_LEN>()?;
        let mut wrapped = nonce.to_vec();
        wrapped.extend(seal(
            &password_key,
            &nonce,
            &kdf_header(self.kdf, &salt),
            self.data_key.as_ref(),
        )?);
        self.salt = salt;
        self.wrapped = wrapped;
        Ok(())
    }

    fn encode(&self) -> Result<Vec<u8>> {
        let mut out = kdf_header(self.kdf, &self.salt);
        out.extend_from_slice(&self.wrapped);
        let nonce = random::<NONCE_LEN>()?;
        out.extend_from_slice(&nonce);
        let body = Zeroizing::new(
            serde_json::to_vec(&self.store).map_err(|e| Error::VaultDamaged(e.to_string()))?,
        );
        let sealed = seal(&self.data_key, &nonce, &out, &body)?;
        out.extend_from_slice(&sealed);
        Ok(out)
    }

    /// Save atomically, owner-only. The previous file stays as `vault.bin.bak` until the new
    /// one has been read back and verified.
    pub fn save(&self) -> Result<()> {
        let bytes = self.encode()?;
        let bak = self.backup_path();
        if self.path.exists() {
            fs::copy(&self.path, &bak)?;
        }
        write_atomic(&self.path, &bytes)?;
        let back = fs::read(&self.path)?;
        let ok = back == bytes
            && open(
                &self.data_key,
                &back[WRAPPED_END..HEADER_LEN],
                &back[..HEADER_LEN],
                &back[HEADER_LEN..],
            )
            .is_some();
        if !ok {
            return Err(Error::VaultDamaged(
                "the saved file did not read back; the previous one is kept as vault.bin.bak"
                    .into(),
            ));
        }
        let _ = fs::remove_file(bak);
        Ok(())
    }

    /// Rotate the data key, wrap it under the new password (fresh salt) and save. Callers that
    /// keep the data key in the OS keychain must store `data_key()` again afterwards.
    pub fn change_password(&mut self, new_password: &str) -> Result<()> {
        self.data_key = Zeroizing::new(random()?);
        self.wrap(new_password)?;
        self.save()
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn backup_path(&self) -> PathBuf {
        let mut p = self.path.clone().into_os_string();
        p.push(".bak");
        p.into()
    }
}

/// Locking: wipe the decrypted contents (the keys wipe themselves through `Zeroizing`).
/// shortcut: copies of `Store` made by callers are not wiped; keep secrets inside the Vault.
impl Drop for Vault {
    fn drop(&mut self) {
        self.store.wipe();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    /// Cheap settings: the KDF cost is not what these tests are about.
    const FAST: KdfParams = KdfParams {
        m_kib: 64,
        t: 1,
        p: 1,
    };

    fn temp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("terminax-vault-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir.join("vault.bin")
    }

    /// A Vault written by the M3 code (commit 337a951), before Profiles had a protocol, plain
    /// consent or Server Stats: it must open as it was, with the new fields at their defaults,
    /// and still open after this code saves it.
    #[test]
    fn a_vault_from_before_m4_opens_unchanged() {
        use crate::profile::{Login, Protocol};
        let path = temp("m3");
        fs::write(&path, include_bytes!("vault/m3.bin")).unwrap();
        assert!(matches!(
            Vault::unlock(&path, "wrong"),
            Err(Error::WrongPassword)
        ));
        for round in 0..2 {
            let v = Vault::unlock(&path, "m3-fixture-password").unwrap();
            let s = &v.store;
            let names: Vec<_> = s.profiles.iter().map(|p| p.name.as_str()).collect();
            assert_eq!(names, ["Bastion", "Web 1", "Pi"], "round {round}");
            let [bastion, web, pi] = &s.profiles[..] else {
                unreachable!()
            };
            assert!(s.profiles.iter().all(|p| p.protocol == Protocol::Ssh
                && !p.plain_ok
                && p.stats.is_none()
                && p.route == crate::profile::Route::Direct));
            assert_eq!(bastion.logins, [Login::Key, Login::Password]);
            assert_eq!(bastion.key.as_deref(), Some("k1"));
            assert_eq!(
                (bastion.folder.as_str(), bastion.color.as_deref()),
                ("Prod", Some("#c0392b"))
            );
            assert_eq!(bastion.tags, ["prod"]);
            assert!(bastion.follow.is_some());
            assert_eq!(
                web.logins,
                [Login::Agent],
                "the single `login` of older Profiles"
            );
            assert_eq!((web.port, web.jump.as_deref()), (2222, Some("bastion")));
            assert_eq!(pi.logins, [Login::KeyboardInteractive]);
            assert_eq!(s.known_hosts.len(), 1);
            assert_eq!(s.known_hosts[0].host, "bastion.example.net");
            assert_eq!(s.keys[0].id, "k1");
            assert_eq!(
                s.secrets.get("password:bastion").map(String::as_str),
                Some("hunter2-fixture")
            );
            assert_eq!(s.history, ["bastion", "web"]);
            let t = &s.transfers[0];
            assert_eq!((t.id, t.dest.as_str()), (7, "deploy@10.0.0.5:2222"));
            assert_eq!((t.items[0].size, t.items[0].done), (1000, 400));
            assert!(
                s.workspace.is_none(),
                "a Vault from before M5 has no workspace"
            );
            assert!(s.snippets.is_empty(), "nor Snippets");
            assert_eq!(s.rules, Default::default(), "nor highlight rules");
            assert!(
                s.logins.is_empty()
                    && s.profiles
                        .iter()
                        .all(|p| p.login_id.is_none() && p.log.is_none()),
                "nor Logins or session logs"
            );
            v.save().unwrap();
        }
    }

    fn sample(path: &Path) -> Vault {
        let mut v = Vault::create_with(path, "correct horse", FAST).unwrap();
        v.store.secrets.insert("prod-db".into(), "hunter2".into());
        v.store.history.push("ssh deploy@prod".into());
        v.store.profiles.push(crate::profile::sample("p1"));
        v.save().unwrap();
        v
    }

    #[test]
    fn round_trip() {
        let p = temp("round");
        let v = sample(&p);
        let back = Vault::unlock(&p, "correct horse").unwrap();
        assert_eq!(back.store, v.store);
        assert!(
            !v.backup_path().exists(),
            "backup removed after a verified save"
        );
        let raw = fs::read(&p).unwrap();
        assert!(
            !raw.windows(7).any(|w| w == b"hunter2"),
            "no plaintext on disk"
        );
    }

    #[test]
    fn a_saved_workspace_reopens_with_the_same_layout() {
        let p = temp("workspace");
        let mut v = sample(&p);
        let w: crate::workspace::Workspace = serde_json::from_value(serde_json::json!({
            "tabs": [{
                "title": null, "activePane": "b", "zoomed": true,
                "layout": {"type": "split", "dir": "row", "sizes": [0.4, 0.6], "children": [
                    {"type": "pane", "id": "a", "cwd": "/home/me"},
                    {"type": "pane", "id": "b", "profile": "p1", "files": "/var/www"},
                ]},
            }],
            "activeTab": 0,
        }))
        .unwrap();
        w.validate().unwrap();
        v.store.workspace = Some(w.clone());
        v.save().unwrap();
        let back = Vault::unlock(&p, "correct horse").unwrap();
        assert_eq!(back.store.workspace, Some(w));
    }

    #[test]
    fn create_refuses_to_overwrite() {
        let p = temp("exists");
        sample(&p);
        assert!(Vault::create_with(&p, "x", FAST).is_err());
        assert!(
            Vault::unlock(&p, "correct horse").is_ok(),
            "original untouched"
        );
    }

    #[test]
    fn wrong_password_fails_cleanly() {
        let p = temp("wrong");
        sample(&p);
        assert!(matches!(
            Vault::unlock(&p, "Correct horse"),
            Err(Error::WrongPassword)
        ));
    }

    #[test]
    fn every_flipped_byte_is_caught() {
        let p = temp("flip");
        sample(&p);
        let good = fs::read(&p).unwrap();
        for i in 0..good.len() {
            let mut bad = good.clone();
            bad[i] ^= 0x01;
            fs::write(&p, &bad).unwrap();
            assert!(
                Vault::unlock(&p, "correct horse").is_err(),
                "flip at byte {i} was accepted"
            );
        }
    }

    #[test]
    fn truncated_files_fail_cleanly() {
        let p = temp("trunc");
        sample(&p);
        let good = fs::read(&p).unwrap();
        for len in [0, 3, 6, 20, HEADER_LEN - 1, HEADER_LEN, good.len() - 1] {
            fs::write(&p, &good[..len]).unwrap();
            assert!(
                Vault::unlock(&p, "correct horse").is_err(),
                "length {len} accepted"
            );
        }
    }

    #[test]
    fn newer_format_is_refused_not_overwritten() {
        let p = temp("newer");
        sample(&p);
        let mut raw = fs::read(&p).unwrap();
        raw[4..6].copy_from_slice(&(FORMAT_VERSION + 1).to_le_bytes());
        fs::write(&p, &raw).unwrap();
        assert!(matches!(
            Vault::unlock(&p, "correct horse"),
            Err(Error::VaultNewer(2))
        ));
        assert_eq!(fs::read(&p).unwrap(), raw);
    }

    #[test]
    fn hostile_kdf_settings_are_refused_before_deriving() {
        let p = temp("kdf");
        sample(&p);
        let mut raw = fs::read(&p).unwrap();
        raw[6..10].copy_from_slice(&u32::MAX.to_le_bytes()); // 4 TiB of memory
        fs::write(&p, &raw).unwrap();
        let start = Instant::now();
        assert!(matches!(
            Vault::unlock(&p, "correct horse"),
            Err(Error::VaultDamaged(_))
        ));
        assert!(start.elapsed().as_millis() < 100);
    }

    #[test]
    fn change_password() {
        let p = temp("change");
        let mut v = sample(&p);
        v.change_password("battery staple").unwrap();
        assert!(matches!(
            Vault::unlock(&p, "correct horse"),
            Err(Error::WrongPassword)
        ));
        assert_eq!(Vault::unlock(&p, "battery staple").unwrap().store, v.store);
    }

    #[test]
    fn keychain_key_unlocks_and_saves() {
        let p = temp("key");
        let v = sample(&p);
        let key = v.data_key();
        let mut k = Vault::unlock_with_key(&p, &key).unwrap();
        assert_eq!(k.store, v.store);
        k.store.history.push("more".into());
        k.save().unwrap();
        assert_eq!(
            Vault::unlock(&p, "correct horse")
                .unwrap()
                .store
                .history
                .len(),
            2
        );
        assert!(matches!(
            Vault::unlock_with_key(&p, &[7u8; 32]),
            Err(Error::WrongPassword)
        ));
        assert!(matches!(
            Vault::unlock_with_key(&p, &[7u8; 3]),
            Err(Error::WrongPassword)
        ));
    }

    #[test]
    fn changing_the_password_rotates_the_data_key() {
        let p = temp("rotate");
        let mut v = sample(&p);
        let old = v.data_key();
        v.change_password("new one").unwrap();
        assert_ne!(*old, *v.data_key());
        assert!(matches!(
            Vault::unlock_with_key(&p, &old),
            Err(Error::WrongPassword)
        ));
    }

    #[cfg(unix)]
    #[test]
    fn the_file_is_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let p = temp("perm");
        sample(&p);
        assert_eq!(
            fs::metadata(&p).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    /// Default cost should make unlock take roughly 0.3–1 s on a desktop (optimized build).
    #[test]
    fn default_cost_is_measured() {
        let p = temp("cost");
        let start = Instant::now();
        drop(Vault::create(&p, "pw").unwrap());
        let create = start.elapsed();
        let start = Instant::now();
        drop(Vault::unlock(&p, "pw").unwrap());
        println!(
            "vault default cost: create {create:?}, unlock {:?}",
            start.elapsed()
        );
    }
}
