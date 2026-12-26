//! Workspace restore (ADR 0016): the Tabs, their splits and sizes, and what each Pane showed,
//! kept in the Vault because it names Profiles and folders. Never scrollback, never a Burner
//! Pane (the UI leaves those out before saving).

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Workspace {
    pub tabs: Vec<Tab>,
    pub active_tab: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tab {
    #[serde(default)]
    pub title: Option<String>,
    pub layout: Node,
    /// The id of the Pane that had focus, one of the layout's.
    pub active_pane: String,
    #[serde(default)]
    pub zoomed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Node {
    Pane(Pane),
    Split {
        dir: Dir,
        children: Vec<Node>,
        sizes: Vec<f64>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Dir {
    Row,
    Column,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pane {
    pub id: String,
    /// The Profile it was opened from; `None` is the local shell.
    #[serde(default)]
    pub profile: Option<String>,
    /// The local shell's last folder.
    #[serde(default)]
    pub cwd: Option<String>,
    /// The File Panel was open on this folder.
    #[serde(default)]
    pub files: Option<String>,
}

/// Generous for real use, small enough that a damaged or hostile layout cannot grow the Vault.
const MAX_TABS: usize = 64;
const MAX_PANES: usize = 64;
const MAX_DEPTH: usize = 16;
const MAX_TEXT: usize = 4096;

fn bad(m: &str) -> Error {
    Error::Config(format!("workspace: {m}"))
}

fn text_ok(s: &str) -> bool {
    s.len() <= MAX_TEXT && !s.chars().any(char::is_control)
}

impl Workspace {
    /// The UI is not trusted: bounded, every split well formed, every Pane id unique.
    pub fn validate(&self) -> Result<()> {
        if self.tabs.len() > MAX_TABS {
            return Err(bad("too many Tabs"));
        }
        if !self.tabs.is_empty() && self.active_tab >= self.tabs.len() {
            return Err(bad("the active Tab is missing"));
        }
        let mut ids = std::collections::HashSet::new();
        for t in &self.tabs {
            if t.title.as_deref().is_some_and(|s| !text_ok(s)) {
                return Err(bad("a Tab title is too long"));
            }
            let mut mine = vec![];
            walk(&t.layout, 0, &mut mine)?;
            if !mine.contains(&t.active_pane.as_str()) {
                return Err(bad("a Tab's active Pane is missing"));
            }
            for id in mine {
                if !ids.insert(id.to_owned()) || ids.len() > MAX_PANES {
                    return Err(bad("Pane ids repeat, or too many Panes"));
                }
            }
        }
        Ok(())
    }
}

fn walk<'a>(n: &'a Node, depth: usize, out: &mut Vec<&'a str>) -> Result<()> {
    if depth > MAX_DEPTH {
        return Err(bad("splits nested too deep"));
    }
    match n {
        Node::Pane(p) => {
            let id_ok = !p.id.is_empty()
                && p.id.len() <= 64
                && p.id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
            if !id_ok
                || p.cwd.as_deref().is_some_and(crate::local::is_network_path)
                || ![&p.profile, &p.cwd, &p.files]
                    .iter()
                    .all(|s| s.as_deref().is_none_or(text_ok))
            {
                return Err(bad("a Pane is malformed"));
            }
            out.push(&p.id);
        }
        Node::Split {
            children, sizes, ..
        } => {
            if children.len() < 2
                || children.len() != sizes.len()
                || sizes.iter().any(|s| !s.is_finite() || *s <= 0.0)
            {
                return Err(bad("a split is malformed"));
            }
            for c in children {
                walk(c, depth + 1, out)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pane(id: &str, profile: Option<&str>) -> Node {
        Node::Pane(Pane {
            id: id.into(),
            profile: profile.map(Into::into),
            cwd: None,
            files: None,
        })
    }

    fn sample() -> Workspace {
        Workspace {
            tabs: vec![
                Tab {
                    title: None,
                    layout: pane("a", None),
                    active_pane: "a".into(),
                    zoomed: false,
                },
                Tab {
                    title: Some("prod".into()),
                    layout: Node::Split {
                        dir: Dir::Row,
                        children: vec![
                            pane("b", Some("web")),
                            Node::Split {
                                dir: Dir::Column,
                                children: vec![pane("c", None), pane("d", Some("db"))],
                                sizes: vec![0.3, 0.7],
                            },
                        ],
                        sizes: vec![0.5, 0.5],
                    },
                    active_pane: "d".into(),
                    zoomed: true,
                },
            ],
            active_tab: 1,
        }
    }

    #[test]
    fn a_nested_layout_passes_and_round_trips() {
        let w = sample();
        w.validate().unwrap();
        let back: Workspace = serde_json::from_str(&serde_json::to_string(&w).unwrap()).unwrap();
        assert_eq!(back, w);
    }

    #[test]
    fn malformed_layouts_are_refused() {
        let cases: Vec<fn(&mut Workspace)> = vec![
            |w| w.active_tab = 5,
            |w| w.tabs[1].active_pane = "zz".into(),
            |w| w.tabs[0].layout = pane("b", None),
            |w| w.tabs[0].layout = pane("../x", None),
            |w| {
                w.tabs[0].layout = Node::Pane(Pane {
                    id: "a".into(),
                    profile: None,
                    cwd: Some("//evil/share".into()),
                    files: None,
                })
            },
            |w| {
                w.tabs[0].layout = Node::Split {
                    dir: Dir::Row,
                    children: vec![pane("a", None)],
                    sizes: vec![1.0],
                }
            },
            |w| {
                w.tabs[0].layout = Node::Split {
                    dir: Dir::Row,
                    children: vec![pane("a", None), pane("e", None)],
                    sizes: vec![f64::NAN, 0.5],
                }
            },
        ];
        for (i, f) in cases.into_iter().enumerate() {
            let mut w = sample();
            f(&mut w);
            assert!(w.validate().is_err(), "case {i}");
        }
    }
}
