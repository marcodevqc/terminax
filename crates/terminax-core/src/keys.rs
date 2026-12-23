//! Private keys for SSH logins. An imported or generated key's text lives in the Vault's
//! secrets as `key:<id>`; a referenced key stays on disk and is read when connecting.

use russh::keys::ssh_key::LineEnding;
use russh::keys::ssh_key::private::Ed25519Keypair;
use russh::keys::{HashAlg, PrivateKey};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{Error, Result};

/// What the Vault shows about a key; never the private part.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyEntry {
    pub id: String,
    pub name: String,
    /// `ssh-ed25519`, `ecdsa-sha2-nistp256`, `ssh-rsa`, ...
    pub kind: String,
    /// OpenSSH public key line, to copy to a server's `authorized_keys`.
    pub public: String,
    pub fingerprint: String,
    pub encrypted: bool,
    /// Set for a key referenced on disk; `None` for one held in the Vault.
    #[serde(default)]
    pub path: Option<String>,
}

pub fn secret_name(id: &str) -> String {
    format!("key:{id}")
}

pub fn passphrase_name(id: &str) -> String {
    format!("passphrase:{id}")
}

fn bad(msg: impl Into<String>) -> Error {
    Error::Key(msg.into())
}

/// Read an OpenSSH private key (encrypted or not) far enough to describe it. The public half
/// of an OpenSSH key is stored in the clear, so no passphrase is needed.
pub fn describe(id: &str, name: &str, text: &str, path: Option<String>) -> Result<KeyEntry> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 100 || name.chars().any(char::is_control) {
        return Err(bad("a name of up to 100 characters is required"));
    }
    let key = parse(text)?;
    let public = key.public_key();
    Ok(KeyEntry {
        id: id.to_owned(),
        name: name.to_owned(),
        kind: public.algorithm().as_str().to_owned(),
        public: crate::ssh::openssh_line(public),
        fingerprint: public.fingerprint(HashAlg::Sha256).to_string(),
        encrypted: key.is_encrypted(),
        path,
    })
}

fn parse(text: &str) -> Result<PrivateKey> {
    if !text.contains("BEGIN OPENSSH PRIVATE KEY") {
        return Err(bad(
            "not an OpenSSH private key (convert it with ssh-keygen -p -f <file>)",
        ));
    }
    PrivateKey::from_openssh(text.trim()).map_err(|e| bad(format!("unreadable key: {e}")))
}

/// A new Ed25519 key in OpenSSH format, unencrypted (the Vault encrypts it).
pub fn generate(comment: &str) -> Result<Zeroizing<String>> {
    let mut seed = Zeroizing::new([0u8; 32]);
    getrandom::fill(seed.as_mut()).map_err(|e| bad(e.to_string()))?;
    let mut key = PrivateKey::from(Ed25519Keypair::from_seed(&seed));
    key.set_comment(comment);
    key.to_openssh(LineEnding::LF)
        .map(|s| Zeroizing::new(s.to_string()))
        .map_err(|e| bad(e.to_string()))
}

#[derive(Debug, PartialEq, Eq)]
pub enum Unlock {
    NeedPassphrase,
    WrongPassphrase,
}

/// The usable key, decrypting it with `passphrase` if it is encrypted.
pub fn unlock(
    text: &str,
    passphrase: Option<&str>,
) -> Result<std::result::Result<PrivateKey, Unlock>> {
    let key = parse(text)?;
    if !key.is_encrypted() {
        return Ok(Ok(key));
    }
    let Some(p) = passphrase else {
        return Ok(Err(Unlock::NeedPassphrase));
    };
    Ok(key.decrypt(p).map_err(|_| Unlock::WrongPassphrase))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENCRYPTED: &str = include_str!("ssh/testkeys/encrypted");

    #[test]
    fn describes_each_key_type() {
        for (file, kind) in [
            (include_str!("ssh/testkeys/ed25519"), "ssh-ed25519"),
            (include_str!("ssh/testkeys/ecdsa"), "ecdsa-sha2-nistp256"),
            (include_str!("ssh/testkeys/rsa"), "ssh-rsa"),
        ] {
            let e = describe("k1", "test", file, None).unwrap();
            assert_eq!(e.kind, kind);
            assert!(e.fingerprint.starts_with("SHA256:"));
            assert!(e.public.starts_with(kind) && !e.encrypted);
        }
    }

    #[test]
    fn encrypted_key_needs_the_right_passphrase() {
        let e = describe("k2", "enc", ENCRYPTED, None).unwrap();
        assert!(e.encrypted, "public half readable without the passphrase");
        assert_eq!(
            unlock(ENCRYPTED, None).unwrap().err(),
            Some(Unlock::NeedPassphrase)
        );
        assert_eq!(
            unlock(ENCRYPTED, Some("wrong")).unwrap().err(),
            Some(Unlock::WrongPassphrase)
        );
        assert!(unlock(ENCRYPTED, Some("correct horse")).unwrap().is_ok());
    }

    #[test]
    fn generated_keys_round_trip() {
        let text = generate("me@terminax").unwrap();
        let e = describe("k3", "new", &text, None).unwrap();
        assert_eq!(e.kind, "ssh-ed25519");
        assert_ne!(
            e.public,
            describe("k4", "new", &generate("x").unwrap(), None)
                .unwrap()
                .public,
            "fresh randomness"
        );
    }

    #[test]
    fn rejects_other_formats_and_bad_names() {
        assert!(describe("k", "x", "-----BEGIN RSA PRIVATE KEY-----\n", None).is_err());
        assert!(describe("k", "x", "garbage", None).is_err());
        assert!(describe("k", " ", include_str!("ssh/testkeys/ed25519"), None).is_err());
    }
}
