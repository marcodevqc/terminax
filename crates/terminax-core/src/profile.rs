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
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    #[serde(default)]
    pub user: String,
    pub login: Login,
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
        if self.jump.as_deref() == Some(self.id.as_str()) {
            return Err(bad("a Profile cannot be its own Jump Host"));
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) fn sample(id: &str) -> Profile {
    Profile {
        id: id.into(),
        name: "prod".into(),
        host: "prod.example.com".into(),
        port: 22,
        user: "deploy".into(),
        login: Login::Password,
        jump: None,
        folder: "Work".into(),
        tags: vec!["web".into()],
        color: Some("#d9a441".into()),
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
        ];
        for (i, f) in cases.into_iter().enumerate() {
            let mut p = sample("a1");
            f(&mut p);
            assert!(p.validate().is_err(), "case {i} should fail: {p:?}");
        }
    }

    #[test]
    fn json_shape_matches_the_ui() {
        let v = serde_json::to_value(sample("a1")).unwrap();
        assert_eq!(v["login"], "password");
        let p: Profile = serde_json::from_value(serde_json::json!({
            "id": "b", "name": "n", "host": "h", "port": 2222, "login": "keyboard-interactive"
        }))
        .unwrap();
        assert_eq!(p.login, Login::KeyboardInteractive);
        assert!(p.folder.is_empty() && p.tags.is_empty() && p.jump.is_none());
    }
}
