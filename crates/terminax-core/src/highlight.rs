//! Highlight rules and triggers (M6-04), kept in the Vault because their patterns can name
//! hosts, users and paths. The UI matches them on a Pane's output, in a worker so a slow
//! pattern cannot freeze it; nothing here matches or runs anything.

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

pub const MAX_RULES: usize = 500;
pub const MAX_PATTERN: usize = 1024;
pub const MAX_SEND: usize = 4096;
const MAX_PROFILES: usize = 1000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Highlight {
    pub id: String,
    /// Plain text, or a regular expression when `regex` is set.
    pub pattern: String,
    #[serde(default)]
    pub regex: bool,
    #[serde(default)]
    pub ignore_case: bool,
    /// `#rrggbb`.
    pub color: String,
    /// Colour the text, or mark the cells behind it.
    #[serde(default)]
    pub style: Style,
    /// The Profiles it applies to; empty means every Pane.
    #[serde(default)]
    pub profiles: Vec<String>,
    #[serde(default = "yes")]
    pub enabled: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Style {
    #[default]
    Text,
    Background,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Trigger {
    pub id: String,
    pub name: String,
    pub pattern: String,
    #[serde(default)]
    pub regex: bool,
    #[serde(default)]
    pub ignore_case: bool,
    pub action: Action,
    #[serde(default)]
    pub profiles: Vec<String>,
    /// Profiles where "send text" was allowed when it first fired ("" is the local shell).
    #[serde(default)]
    pub allowed: Vec<String>,
    #[serde(default = "yes")]
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Action {
    /// A desktop notification, only while the window is not focused.
    Notify,
    Bell,
    /// Typed into the Pane; never in a Burner Session, and asked the first time per Profile.
    Send {
        text: String,
        #[serde(default)]
        enter: bool,
    },
}

/// The rules and triggers, saved together.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rules {
    pub highlights: Vec<Highlight>,
    pub triggers: Vec<Trigger>,
}

fn yes() -> bool {
    true
}

fn bad(m: &str) -> Error {
    Error::Config(format!("highlights: {m}"))
}

fn id_ok(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn color_ok(c: &str) -> bool {
    c.len() == 7 && c.starts_with('#') && c[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

fn scope_ok(profiles: &[String]) -> bool {
    profiles.len() <= MAX_PROFILES && profiles.iter().all(|p| p.len() <= 128)
}

/// The limits the lists must keep before they go into the Vault. Regex syntax is the UI's to
/// check: patterns run in its engine, not this one.
pub fn validate(r: &Rules) -> Result<()> {
    if r.highlights.len() > MAX_RULES || r.triggers.len() > MAX_RULES {
        return Err(bad("more than 500 rules or triggers"));
    }
    let mut ids = std::collections::HashSet::new();
    let pattern_ok = |p: &str| !p.is_empty() && p.len() <= MAX_PATTERN;
    for h in &r.highlights {
        if !id_ok(&h.id) || !ids.insert(h.id.as_str()) {
            return Err(bad("an id is malformed or repeats"));
        }
        if !pattern_ok(&h.pattern) || !color_ok(&h.color) || !scope_ok(&h.profiles) {
            return Err(bad(
                "a rule needs a pattern of 1 to 1,024 bytes and a #rrggbb colour",
            ));
        }
    }
    for t in &r.triggers {
        if !id_ok(&t.id) || !ids.insert(t.id.as_str()) {
            return Err(bad("an id is malformed or repeats"));
        }
        if t.name.trim().is_empty() || t.name.chars().count() > 200 {
            return Err(bad("a trigger needs a name of at most 200 characters"));
        }
        if !pattern_ok(&t.pattern) || !scope_ok(&t.profiles) || !scope_ok(&t.allowed) {
            return Err(bad("a trigger needs a pattern of 1 to 1,024 bytes"));
        }
        if let Action::Send { text, .. } = &t.action
            && (text.is_empty() || text.len() > MAX_SEND)
        {
            return Err(bad("a trigger's text must be 1 byte to 4 KiB"));
        }
    }
    Ok(())
}

/// A trigger's "yes" was given to its pattern and its action: when either changes, the Profiles
/// that said yes are asked again.
pub fn revoke_changed(next: &mut Rules, before: &Rules) {
    for t in &mut next.triggers {
        let same = before.triggers.iter().any(|b| {
            b.id == t.id
                && b.pattern == t.pattern
                && b.regex == t.regex
                && b.ignore_case == t.ignore_case
                && b.action == t.action
        });
        if !same {
            t.allowed.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits() {
        let mut r: Rules = serde_json::from_value(serde_json::json!({
            "highlights": [{"id": "err", "pattern": "error", "color": "#ff5555"}],
            "triggers": [{"id": "done", "name": "Build done", "pattern": "BUILD SUCCESSFUL",
                          "action": {"kind": "send", "text": "make deploy", "enter": true}}]
        }))
        .unwrap();
        assert!(r.highlights[0].enabled && r.highlights[0].style == Style::Text);
        validate(&r).unwrap();

        r.highlights[0].color = "red".into();
        assert!(validate(&r).is_err(), "colour must be #rrggbb");
        r.highlights[0].color = "#ff5555".into();
        r.triggers[0].id = "err".into();
        assert!(validate(&r).is_err(), "ids are unique across both lists");
        r.triggers[0].id = "done".into();
        r.triggers[0].action = Action::Send {
            text: String::new(),
            enter: false,
        };
        assert!(validate(&r).is_err(), "empty send text");
        r.triggers[0].action = Action::Notify;
        r.triggers[0].pattern = "x".repeat(MAX_PATTERN + 1);
        assert!(validate(&r).is_err(), "pattern too long");
    }

    #[test]
    fn a_changed_trigger_is_asked_again() {
        let before: Rules = serde_json::from_value(serde_json::json!({
            "triggers": [{"id": "t", "name": "T", "pattern": "done", "allowed": ["web-1"],
                          "action": {"kind": "send", "text": "ls"}}]
        }))
        .unwrap();
        let mut same = before.clone();
        same.triggers[0].name = "Renamed".into();
        revoke_changed(&mut same, &before);
        assert_eq!(
            same.triggers[0].allowed,
            ["web-1"],
            "a new name keeps the yes"
        );
        let mut changed = before.clone();
        changed.triggers[0].action = Action::Send {
            text: "rm -rf ~".into(),
            enter: true,
        };
        revoke_changed(&mut changed, &before);
        assert!(
            changed.triggers[0].allowed.is_empty(),
            "new text: asked again"
        );
        let mut pattern = before.clone();
        pattern.triggers[0].pattern = ".*".into();
        revoke_changed(&mut pattern, &before);
        assert!(
            pattern.triggers[0].allowed.is_empty(),
            "new pattern: asked again"
        );
    }
}
