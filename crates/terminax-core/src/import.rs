//! Importers (M4-05): another tool's saved sessions turned into a [`Plan`]. Nothing is saved
//! until the user confirms it (M4-06). Parsers are pure functions over bytes, bounded
//! ([`MAX_FILE`], [`MAX_LINE`]) and panic-free; formats are learned from the tools' exports and
//! documentation, never from their code (ADR 0002).

pub mod moba;
pub mod putty;
pub mod ssh_config;

#[cfg(test)]
mod tests;

use std::collections::HashMap;

use serde::Serialize;

use crate::profile::{Login, Profile, Protocol};

/// Largest file read, includes counted together.
pub const MAX_FILE: usize = 4 << 20;
/// Longer lines are skipped.
pub const MAX_LINE: usize = 64 << 10;
/// Most Profiles, and most skipped entries listed, in one plan.
pub const MAX_ENTRIES: usize = 5000;

/// One Profile to create.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Planned {
    pub name: String,
    pub folder: String,
    pub protocol: Protocol,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub logins: Vec<Login>,
    /// A private key file to read into the Vault (OpenSSH, or PuTTY's `.ppk`, converted).
    pub key_path: Option<String>,
    /// This Profile's Jump Host, as an index into [`Plan::profiles`].
    pub jump: Option<usize>,
    /// An existing Profile with the same protocol, host, port and user: not created again.
    pub duplicate: Option<String>,
    /// What was not carried over, for the user.
    pub notes: Vec<String>,
    /// The Proxy Route it came with (PuTTY's SOCKS 5).
    pub route: crate::profile::Route,
    /// A serial session's line settings (M7-02); `host` then holds the port name.
    pub serial: Option<crate::serial::SerialSpec>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Skipped {
    pub name: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Plan {
    pub profiles: Vec<Planned>,
    /// Every key file the Profiles name, once each.
    pub keys: Vec<String>,
    pub skipped: Vec<Skipped>,
    /// Settings read but not imported (ssh config keywords Terminax has no use for).
    pub ignored: usize,
    pub notes: Vec<String>,
}

impl Planned {
    fn new(name: &str, protocol: Protocol, host: &str, port: u16, user: &str) -> Self {
        Planned {
            name: line_text(name, 100),
            folder: String::new(),
            protocol,
            host: host.trim().to_owned(),
            port: if port == 0 {
                protocol.default_port()
            } else {
                port
            },
            user: user.trim().to_owned(),
            logins: match protocol {
                Protocol::Ssh => vec![Login::Password],
                Protocol::Telnet | Protocol::Rdp | Protocol::Vnc => vec![],
                _ if user.trim().is_empty() => vec![Login::Anonymous],
                _ => vec![Login::Password],
            },
            key_path: None,
            jump: None,
            route: Default::default(),
            serial: None,
            duplicate: None,
            notes: Vec::new(),
        }
    }

    /// The Profile to save, once its key is in the Vault (`key`) and its Jump Host has an id.
    /// Without a key, key login is dropped.
    pub fn to_profile(&self, id: String, key: Option<String>, jump: Option<String>) -> Profile {
        let mut logins = self.logins.clone();
        if key.is_none() {
            logins.retain(|l| *l != Login::Key);
        }
        if logins.is_empty() && self.protocol == Protocol::Ssh {
            logins.push(Login::Password);
        }
        Profile {
            id,
            name: if self.name.is_empty() {
                self.host.clone()
            } else {
                self.name.clone()
            },
            protocol: self.protocol,
            host: self.host.clone(),
            port: self.port,
            user: self.user.clone(),
            logins,
            key,
            jump,
            folder: self.folder.clone(),
            tags: Vec::new(),
            color: None,
            follow: None,
            plain_ok: false,
            stats: None,
            route: self.route.clone(),
            forwards: Vec::new(),
            log: None,
            login_id: None,
            serial: self.serial.clone(),
            x11: None,
            desktop: None,
        }
    }

    fn same_server(&self, protocol: Protocol, host: &str, port: u16, user: &str) -> bool {
        self.protocol == protocol
            && self.host.eq_ignore_ascii_case(host)
            && self.port == port
            && self.user == user
    }
}

impl Plan {
    /// Mark Profiles that already exist (same protocol, host, port and user).
    pub fn mark_duplicates(&mut self, existing: &[Profile]) {
        for p in &mut self.profiles {
            p.duplicate = existing
                .iter()
                .find(|e| p.same_server(e.protocol, &e.host, e.port, &e.user))
                .map(|e| e.id.clone());
        }
    }
}

/// Collects a Plan: checks each Profile as the Vault would, and folds repeats into one.
#[derive(Default)]
struct Builder {
    plan: Plan,
    /// (protocol, host in lower case, port, user) of each planned Profile, to its index.
    servers: HashMap<(u8, String, u16, String), usize>,
}

impl Builder {
    /// The index of `p` in the plan, or of the earlier entry for the same server; `None` if
    /// it would not be a valid Profile (it is listed as skipped).
    fn add(&mut self, mut p: Planned) -> Option<usize> {
        p.folder = line_text(&p.folder, 100);
        let server = (
            p.protocol as u8,
            p.host.to_ascii_lowercase(),
            p.port,
            p.user.clone(),
        );
        if let Some(&i) = self.servers.get(&server) {
            let reason = format!(
                "same server as \u{201c}{}\u{201d}",
                self.plan.profiles[i].name
            );
            self.skip(&p.name, reason);
            return Some(i);
        }
        if self.plan.profiles.len() >= MAX_ENTRIES {
            self.note("Only the first 5000 sessions are imported.");
            return None;
        }
        let key = p.key_path.as_ref().map(|_| "k".to_owned());
        if let Err(e) = p.to_profile("import".into(), key, None).validate() {
            let reason = e.to_string();
            let reason = reason.strip_prefix("invalid Profile: ").unwrap_or(&reason);
            self.skip(&p.name, reason.to_owned());
            return None;
        }
        self.plan.profiles.push(p);
        self.servers.insert(server, self.plan.profiles.len() - 1);
        Some(self.plan.profiles.len() - 1)
    }

    fn skip(&mut self, name: &str, reason: impl Into<String>) {
        if self.plan.skipped.len() >= MAX_ENTRIES {
            return self.note("More entries were skipped than are listed.");
        }
        self.plan.skipped.push(Skipped {
            name: line_text(name, 100),
            reason: reason.into(),
        });
    }

    fn note(&mut self, note: impl Into<String>) {
        let note = note.into();
        if !self.plan.notes.contains(&note) {
            self.plan.notes.push(note);
        }
    }

    /// Set `from`'s Jump Host to `to` unless that makes a loop or replaces one already set.
    fn set_jump(&mut self, from: usize, to: usize) -> bool {
        let mut at = Some(to);
        for _ in 0..=crate::profile::MAX_JUMPS {
            match at {
                Some(i) if i == from => return false,
                Some(i) => at = self.plan.profiles[i].jump,
                None => break,
            }
        }
        if at.is_some() || self.plan.profiles[from].jump.is_some() {
            return false;
        }
        self.plan.profiles[from].jump = Some(to);
        true
    }

    fn finish(mut self) -> Plan {
        for p in &self.plan.profiles {
            if let Some(k) = &p.key_path
                && !self.plan.keys.contains(k)
            {
                self.plan.keys.push(k.clone());
            }
        }
        self.plan
    }
}

/// Whether `path` may be opened: never a network or device path (`\\server\share`,
/// `//server/share`, `\\?\...`, `\\.\...`), which on Windows would reach out to
/// another machine (leaking the user's NTLM hash) just to read an imported file's reference.
pub fn local(path: &str) -> bool {
    let mut c = path.chars();
    !matches!((c.next(), c.next()), (Some('/' | '\\'), Some('/' | '\\')))
}

/// The text of a file: UTF-16 with a byte-order mark (regedit's default), UTF-8, or else
/// Windows' ANSI read as Latin-1. `None` past [`MAX_FILE`].
fn decode(bytes: &[u8]) -> Option<String> {
    if bytes.len() > MAX_FILE {
        return None;
    }
    let utf16 = |be: bool| {
        let units = bytes[2..].as_chunks::<2>().0.iter().map(|&b| {
            if be {
                u16::from_be_bytes(b)
            } else {
                u16::from_le_bytes(b)
            }
        });
        char::decode_utf16(units)
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect()
    };
    Some(match bytes {
        [0xFF, 0xFE, ..] => utf16(false),
        [0xFE, 0xFF, ..] => utf16(true),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => match std::str::from_utf8(bytes) {
            Ok(s) => s.to_owned(),
            Err(_) => bytes.iter().map(|&b| b as char).collect(),
        },
    })
}

/// Lines without their ending; those over [`MAX_LINE`] are dropped and counted.
fn lines(text: &str) -> (impl Iterator<Item = &str>, usize) {
    let long = text.split('\n').filter(|l| l.len() > MAX_LINE).count();
    let it = text
        .split('\n')
        .filter(|l| l.len() <= MAX_LINE)
        .map(|l| l.strip_suffix('\r').unwrap_or(l));
    (it, long)
}

/// `s` on one line: control characters dropped, trimmed, at most `max` characters.
fn line_text(s: &str, max: usize) -> String {
    s.chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .chars()
        .take(max)
        .collect()
}
