//! Profiles: saved recipes for reaching one host, stored in the Vault.

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Login {
    Password,
    Key,
    Agent,
    KeyboardInteractive,
    /// FTP's `anonymous` user.
    Anonymous,
}

/// How a Profile reaches its host. Profiles saved before there was a choice are SSH.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Protocol {
    #[default]
    Ssh,
    Telnet,
    Ftp,
    /// `AUTH TLS` on the FTP port.
    FtpsExplicit,
    /// TLS from the first byte, usually on port 990.
    FtpsImplicit,
}

impl Protocol {
    pub fn default_port(self) -> u16 {
        match self {
            Protocol::Ssh => 22,
            Protocol::Telnet => 23,
            Protocol::Ftp | Protocol::FtpsExplicit => 21,
            Protocol::FtpsImplicit => 990,
        }
    }

    pub fn is_ftp(self) -> bool {
        matches!(
            self,
            Protocol::Ftp | Protocol::FtpsExplicit | Protocol::FtpsImplicit
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub protocol: Protocol,
    pub host: String,
    pub port: u16,
    #[serde(default)]
    pub user: String,
    /// Login methods, tried in this order. Profiles saved with a single `login` still open.
    #[serde(alias = "login", deserialize_with = "one_or_many")]
    pub logins: Vec<Login>,
    /// A key id from the Vault's keys, for `Login::Key`.
    #[serde(default)]
    pub key: Option<String>,
    /// Another Profile's id, used as the Jump Host.
    #[serde(default)]
    pub jump: Option<String>,
    /// One level of folders; empty means the top level.
    #[serde(default)]
    pub folder: String,
    #[serde(default)]
    pub tags: Vec<String>,
    /// `#rrggbb`
    #[serde(default)]
    pub color: Option<String>,
    /// Type the folder-following hook (ADR 0009) for this shell after each login.
    #[serde(default)]
    pub follow: Option<FollowShell>,
    /// The user asked not to be warned again that this Profile's protocol is not encrypted
    /// (Telnet, plain FTP). Cleared when the protocol, host or port changes.
    #[serde(default)]
    pub plain_ok: bool,
    /// Server Stats for this Profile; `None` follows the setting.
    #[serde(default)]
    pub stats: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FollowShell {
    Bash,
    Zsh,
}

fn one_or_many<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Vec<Login>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMany {
        One(Login),
        Many(Vec<Login>),
    }
    Ok(match OneOrMany::deserialize(d)? {
        OneOrMany::One(l) => vec![l],
        OneOrMany::Many(v) => v,
    })
}

fn bad(msg: &str) -> Error {
    Error::Profile(msg.into())
}

/// Plain text: no control characters, at most `max` characters.
fn text(s: &str, max: usize) -> bool {
    s.chars().count() <= max && !s.chars().any(char::is_control)
}

impl Profile {
    /// The same rules the dialog shows inline; checked again here because the UI is not trusted.
    pub fn validate(&self) -> Result<()> {
        let id_ok = !self.id.is_empty()
            && self.id.len() <= 64
            && self
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-');
        if !id_ok {
            return Err(bad("invalid id"));
        }
        if self.name.trim().is_empty() || !text(&self.name, 100) {
            return Err(bad("a name of up to 100 characters is required"));
        }
        let h = &self.host;
        // A leading '-' could read as an option to any tool the host is handed to.
        if h.is_empty()
            || h.len() > 253
            || h.starts_with('-')
            || h.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(bad("the host is required and cannot contain spaces"));
        }
        if self.port == 0 {
            return Err(bad("the port must be between 1 and 65535"));
        }
        if self.user.starts_with('-')
            || !text(&self.user, 64)
            || self.user.contains(char::is_whitespace)
        {
            return Err(bad("the user name cannot contain spaces"));
        }
        if !text(&self.folder, 100) {
            return Err(bad("the folder name is too long"));
        }
        if self.tags.len() > 32
            || self
                .tags
                .iter()
                .any(|t| t.trim().is_empty() || !text(t, 32))
        {
            return Err(bad("up to 32 tags of up to 32 characters each"));
        }
        if self
            .color
            .as_deref()
            .is_some_and(|c| crate::theme::parse_hex(c).is_none())
        {
            return Err(bad("the colour must be #rrggbb"));
        }
        let mut seen = self.logins.clone();
        seen.sort_by_key(|l| *l as u8);
        seen.dedup();
        if seen.len() != self.logins.len() {
            return Err(bad("choose each login method once"));
        }
        match self.protocol {
            Protocol::Ssh => {
                if self.logins.is_empty() || self.logins.contains(&Login::Anonymous) {
                    return Err(bad("choose at least one SSH login method"));
                }
            }
            // The server asks in the terminal; nothing is typed for the user.
            Protocol::Telnet if !self.logins.is_empty() => {
                return Err(bad("Telnet logs in inside the terminal: no login method"));
            }
            Protocol::Telnet => {}
            _ => {
                if !matches!(self.logins[..], [Login::Password] | [Login::Anonymous]) {
                    return Err(bad("FTP logs in with a password or anonymously"));
                }
                if self.logins[0] == Login::Password && self.user.is_empty() {
                    return Err(bad("FTP with a password needs a user name"));
                }
            }
        }
        if self.protocol != Protocol::Ssh {
            if self.key.is_some() {
                return Err(bad("only SSH Profiles use a key"));
            }
            if self.jump.is_some() {
                return Err(bad("only SSH Profiles go through a Jump Host"));
            }
            if self.follow.is_some() {
                return Err(bad("only SSH Profiles follow the shell's folder"));
            }
        }
        if let Some(k) = &self.key
            && (k.is_empty()
                || k.len() > 64
                || !k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
        {
            return Err(bad("invalid key id"));
        }
        if self.jump.as_deref() == Some(self.id.as_str()) {
            return Err(bad("a Profile cannot be its own Jump Host"));
        }
        Ok(())
    }
}

/// Most Jump Hosts in front of one Profile; OpenSSH has no limit, but a longer chain is a mistake.
pub const MAX_JUMPS: usize = 8;

/// The Profile `id` and its Jump Hosts, destination first, then each Jump Host in turn. Fails
/// on a missing Profile, a loop, or more than [`MAX_JUMPS`] Jump Hosts.
pub fn chain<'a>(all: &'a [Profile], id: &str) -> Result<Vec<&'a Profile>> {
    let find = |id: &str| all.iter().find(|p| p.id == id);
    let mut out =
        vec![find(id).ok_or_else(|| Error::Profile("this Profile no longer exists".into()))?];
    while let Some(next) = out.last().and_then(|p| p.jump.as_deref()) {
        if let Some(at) = out.iter().position(|p| p.id == next) {
            let names: Vec<&str> = out[at..]
                .iter()
                .map(|p| p.name.as_str())
                .chain([out[at].name.as_str()])
                .collect();
            return Err(Error::Profile(format!(
                "these Jump Hosts form a loop: {}",
                names.join(" → ")
            )));
        }
        if out.len() > MAX_JUMPS {
            return Err(Error::Profile(format!(
                "more than {MAX_JUMPS} Jump Hosts in a row"
            )));
        }
        out.push(
            find(next)
                .ok_or_else(|| Error::Profile("the Jump Host Profile no longer exists".into()))?,
        );
    }
    if out[1..].iter().any(|p| p.protocol != Protocol::Ssh) {
        return Err(Error::Profile("a Jump Host must be an SSH Profile".into()));
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) fn sample(id: &str) -> Profile {
    Profile {
        id: id.into(),
        name: "prod".into(),
        protocol: Protocol::Ssh,
        host: "prod.example.com".into(),
        port: 22,
        user: "deploy".into(),
        logins: vec![Login::Password],
        key: None,
        jump: None,
        folder: "Work".into(),
        tags: vec!["web".into()],
        color: Some("#d9a441".into()),
        follow: None,
        plain_ok: false,
        stats: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_profile_passes() {
        sample("a1").validate().unwrap();
    }

    #[test]
    fn rejects_bad_fields() {
        let cases: Vec<fn(&mut Profile)> = vec![
            |p| p.host.clear(),
            |p| p.host = "a b".into(),
            |p| p.host = "-oProxyCommand=x".into(),
            |p| p.port = 0,
            |p| p.name = "  ".into(),
            |p| p.user = "a b".into(),
            |p| p.id = "../x".into(),
            |p| p.color = Some("red".into()),
            |p| p.tags = vec!["".into()],
            |p| p.jump = Some("a1".into()),
            |p| p.folder = "x\u{0}".into(),
            |p| p.logins.clear(),
            |p| p.logins = vec![Login::Key, Login::Key],
            |p| p.key = Some("../k".into()),
            |p| p.logins = vec![Login::Anonymous],
            |p| {
                p.protocol = Protocol::Ftp;
                p.user.clear();
            },
            |p| p.protocol = Protocol::Telnet,
            |p| {
                p.protocol = Protocol::Ftp;
                p.logins = vec![Login::Password, Login::Anonymous];
            },
            |p| {
                p.protocol = Protocol::FtpsImplicit;
                p.logins = vec![Login::Key];
            },
            |p| {
                p.protocol = Protocol::Telnet;
                p.logins.clear();
                p.jump = Some("b".into());
            },
            |p| {
                p.protocol = Protocol::Ftp;
                p.key = Some("k".into());
            },
            |p| {
                p.protocol = Protocol::Telnet;
                p.logins.clear();
                p.follow = Some(FollowShell::Bash);
            },
        ];
        for (i, f) in cases.into_iter().enumerate() {
            let mut p = sample("a1");
            f(&mut p);
            assert!(p.validate().is_err(), "case {i} should fail: {p:?}");
        }
    }

    #[test]
    fn each_protocol_has_its_logins_and_port() {
        let ok = |protocol, logins: Vec<Login>| {
            Profile {
                protocol,
                logins,
                port: protocol.default_port(),
                ..sample("a1")
            }
            .validate()
        };
        ok(Protocol::Telnet, vec![]).unwrap();
        ok(Protocol::Ftp, vec![Login::Anonymous]).unwrap();
        ok(Protocol::FtpsExplicit, vec![Login::Password]).unwrap();
        ok(Protocol::FtpsImplicit, vec![Login::Password]).unwrap();
        let ports: Vec<u16> = [
            Protocol::Ssh,
            Protocol::Telnet,
            Protocol::Ftp,
            Protocol::FtpsExplicit,
            Protocol::FtpsImplicit,
        ]
        .map(Protocol::default_port)
        .into();
        assert_eq!(ports, [22, 23, 21, 21, 990]);
        let v = serde_json::to_value(Protocol::FtpsImplicit).unwrap();
        assert_eq!(v, "ftps-implicit");
    }

    #[test]
    fn a_jump_host_must_speak_ssh() {
        let mut all = linked(&[("a", Some("b")), ("b", None)]);
        all[1].protocol = Protocol::Telnet;
        let e = chain(&all, "a").unwrap_err().to_string();
        assert!(e.contains("SSH"), "{e}");
    }

    #[test]
    fn json_shape_matches_the_ui() {
        let v = serde_json::to_value(sample("a1")).unwrap();
        assert_eq!(v["logins"], serde_json::json!(["password"]));
        let p: Profile = serde_json::from_value(serde_json::json!({
            "id": "b", "name": "n", "host": "h", "port": 2222, "login": "keyboard-interactive"
        }))
        .unwrap();
        assert_eq!(
            p.logins,
            vec![Login::KeyboardInteractive],
            "a single legacy `login` still reads"
        );
        assert!(p.folder.is_empty() && p.tags.is_empty() && p.jump.is_none());
        assert_eq!(
            p.protocol,
            Protocol::Ssh,
            "Profiles saved before protocols are SSH"
        );
    }

    fn linked(links: &[(&str, Option<&str>)]) -> Vec<Profile> {
        links
            .iter()
            .map(|(id, jump)| Profile {
                name: id.to_uppercase(),
                jump: jump.map(Into::into),
                ..sample(id)
            })
            .collect()
    }

    #[test]
    fn chains_follow_jump_hosts_and_refuse_loops() {
        let ids =
            |r: Result<Vec<&Profile>>| r.unwrap().iter().map(|p| p.id.clone()).collect::<Vec<_>>();
        let all = linked(&[("a", Some("b")), ("b", Some("c")), ("c", None)]);
        assert_eq!(ids(chain(&all, "a")), ["a", "b", "c"]);
        assert_eq!(ids(chain(&all, "c")), ["c"]);

        let looped = linked(&[("a", Some("b")), ("b", Some("c")), ("c", Some("b"))]);
        let e = chain(&looped, "a").unwrap_err().to_string();
        assert!(e.contains("B → C → B"), "{e}");

        assert!(chain(&linked(&[("a", Some("gone"))]), "a").is_err());
        let long: Vec<(String, Option<String>)> = (0..=MAX_JUMPS + 1)
            .map(|i| (format!("p{i}"), Some(format!("p{}", i + 1))))
            .collect();
        let long: Vec<Profile> = long
            .iter()
            .map(|(id, j)| Profile {
                jump: if id == &format!("p{}", MAX_JUMPS + 1) {
                    None
                } else {
                    j.clone()
                },
                ..sample(id)
            })
            .collect();
        assert!(
            chain(&long, "p0")
                .unwrap_err()
                .to_string()
                .contains("more than")
        );
        assert_eq!(
            chain(&long, "p1").unwrap().len(),
            MAX_JUMPS + 1,
            "exactly the limit is fine"
        );
    }
}
