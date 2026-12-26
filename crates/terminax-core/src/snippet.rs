//! Snippets (M6-01): saved commands with variables, kept in the Vault because their text can
//! name hosts and paths. The UI fills the variables and types the body into a Pane; nothing
//! here runs anything.

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

pub const MAX_SNIPPETS: usize = 1000;
pub const MAX_BODY: usize = 64 * 1024;
const MAX_NAME: usize = 200;
const MAX_TAGS: usize = 32;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snippet {
    pub id: String,
    pub name: String,
    /// One or more lines; `{{name}}` and `{{name:default}}` are filled when it runs.
    pub body: String,
    #[serde(default)]
    pub tags: Vec<String>,
    /// The Profiles it is offered for; empty means every Pane.
    #[serde(default)]
    pub profiles: Vec<String>,
    /// Send a newline after the body; otherwise it is left on the prompt to check.
    #[serde(default)]
    pub run: bool,
    /// Shown on the button bar (M6-02).
    #[serde(default)]
    pub pinned: bool,
    /// Keys that run it from anywhere (M6-09), e.g. `Ctrl+Alt+D`.
    #[serde(default)]
    pub keys: Option<String>,
}

fn bad(m: &str) -> Error {
    Error::Config(format!("snippets: {m}"))
}

fn id_ok(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// The limits a whole list must keep before it goes into the Vault.
pub fn validate(all: &[Snippet]) -> Result<()> {
    if all.len() > MAX_SNIPPETS {
        return Err(bad("more than 1,000 Snippets"));
    }
    let mut ids = std::collections::HashSet::new();
    for s in all {
        if !id_ok(&s.id) || !ids.insert(s.id.as_str()) {
            return Err(bad("a Snippet id is malformed or repeats"));
        }
        if s.name.trim().is_empty() || s.name.chars().count() > MAX_NAME {
            return Err(bad("a Snippet needs a name of at most 200 characters"));
        }
        if s.body.is_empty() || s.body.len() > MAX_BODY {
            return Err(bad("a Snippet's text must be 1 byte to 64 KiB"));
        }
        if s.keys
            .as_ref()
            .is_some_and(|k| k.is_empty() || k.len() > 64)
        {
            return Err(bad("a Snippet's keys are empty or too long"));
        }
        if s.tags.len() > MAX_TAGS || s.tags.iter().any(|t| t.is_empty() || t.len() > 64) {
            return Err(bad("too many tags, or a tag is empty or too long"));
        }
        if s.profiles.len() > MAX_SNIPPETS
            || s.profiles.iter().any(|p| p.is_empty() || p.len() > 128)
        {
            return Err(bad("a Snippet names too many Profiles"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(id: &str) -> Snippet {
        Snippet {
            id: id.into(),
            name: "Tail the log".into(),
            body: "tail -f {{file:/var/log/syslog}}".into(),
            tags: vec!["logs".into()],
            profiles: vec![],
            run: true,
            pinned: false,
            keys: None,
        }
    }

    #[test]
    fn limits() {
        validate(&[s("a"), s("b")]).unwrap();
        type Edit = fn(&mut Snippet);
        let cases: [Edit; 6] = [
            |x| x.id = "../x".into(),
            |x| x.name = "  ".into(),
            |x| x.body = String::new(),
            |x| x.body = "x".repeat(MAX_BODY + 1),
            |x| x.tags = vec![String::new()],
            |x| x.tags = vec!["t".into(); MAX_TAGS + 1],
        ];
        for edit in cases {
            let mut x = s("a");
            edit(&mut x);
            assert!(validate(&[x]).is_err());
        }
        assert!(validate(&[s("a"), s("a")]).is_err(), "ids repeat");
        let many: Vec<_> = (0..=MAX_SNIPPETS).map(|i| s(&format!("s{i}"))).collect();
        assert!(validate(&many).is_err(), "more than the limit");
    }
}
