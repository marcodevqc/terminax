//! `config.toml`: non-sensitive UI settings only (ADR 0004). Everything else lives in the Vault.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::fsutil::write_atomic;
use crate::local::ShellSpec;
use crate::{Error, Result};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub appearance: Appearance,
    pub terminal: Terminal,
    pub shell: ShellSpec,
    pub vault: VaultSettings,
    pub files: Files,
    pub keys: Keys,
}

/// Rebound shortcuts (M6-09): a shortcut's id and its keys, or "" to clear it. Shortcuts not
/// named keep their default. Bindings that type text live on Snippets, in the Vault.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Keys {
    pub bindings: std::collections::BTreeMap<String, String>,
}

/// The File Panel and the Transfer Queue.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Files {
    /// Width of the File Panel, in CSS pixels.
    pub panel_width: u32,
    pub show_hidden: bool,
    /// The local folder downloads went to last.
    pub download_dir: Option<String>,
    pub transfers_per_session: u32,
    /// The program "Edit" opens a remote file with; empty is the system's default for its type.
    pub editor: String,
    pub editor_args: Vec<String>,
}

impl Default for Files {
    fn default() -> Self {
        Self {
            panel_width: 380,
            show_hidden: false,
            download_dir: None,
            transfers_per_session: crate::transfer::DEFAULT_LIMIT as u32,
            editor: String::new(),
            editor_args: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct VaultSettings {
    /// Lock after this many idle minutes; 0 never auto-locks.
    pub auto_lock_minutes: u32,
    /// Bring the Tabs back after a restart (ADR 0016).
    pub restore_workspace: bool,
}

impl Default for VaultSettings {
    fn default() -> Self {
        Self {
            auto_lock_minutes: 15,
            restore_workspace: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Appearance {
    /// Theme id, built-in or imported.
    pub theme: String,
    /// `None` uses the theme's own accent.
    pub accent: Option<String>,
    pub density: Density,
    /// The Snippet button bar under the Tab strip (M6-02), off by default.
    pub snippet_bar: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Density {
    Compact,
    Comfortable,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Terminal {
    pub font_family: String,
    pub font_size: f32,
    pub line_height: f32,
    pub ligatures: bool,
    pub cursor_style: CursorStyle,
    pub cursor_blink: bool,
    pub scrollback: u32,
    pub bell: Bell,
    pub copy_on_select: bool,
    pub right_click: RightClick,
    pub renderer: Renderer,
    /// Server Stats under SSH Panes (ADR 0012); a Profile can override it.
    pub server_stats: bool,
    /// The built-in highlight rules (errors, warnings, addresses, UUIDs) (M6-04).
    pub builtin_highlights: bool,
    /// The X display X11 forwarding reaches (M7-03); empty uses DISPLAY, else localhost:0.
    pub x11_display: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CursorStyle {
    Block,
    Bar,
    Underline,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Bell {
    None,
    Visual,
    Sound,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RightClick {
    Menu,
    Paste,
    SelectWord,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Renderer {
    Auto,
    Webgl,
    Dom,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            theme: "graphite".into(),
            accent: None,
            density: Density::Comfortable,
            snippet_bar: false,
        }
    }
}

impl Default for Terminal {
    fn default() -> Self {
        Self {
            font_family: "JetBrains Mono".into(),
            font_size: 14.0,
            line_height: 1.2,
            ligatures: true,
            cursor_style: CursorStyle::Block,
            cursor_blink: true,
            scrollback: 10_000,
            bell: Bell::Visual,
            copy_on_select: false,
            right_click: RightClick::Menu,
            renderer: Renderer::Auto,
            server_stats: true,
            builtin_highlights: false,
            x11_display: String::new(),
        }
    }
}

impl Config {
    pub fn validate(&self) -> Result<()> {
        let t = &self.terminal;
        let bad = |m: &str| Err(Error::Config(m.into()));
        if !t.x11_display.is_empty()
            && crate::x11::parse_display(&t.x11_display).is_none_or(|_| {
                t.x11_display.len() > 256 || t.x11_display.chars().any(char::is_control)
            })
        {
            return bad("terminal.x11_display must be an X display such as :0 or localhost:0");
        }
        if !(6.0..=72.0).contains(&t.font_size) {
            return bad("terminal.font_size must be between 6 and 72");
        }
        if !(0.8..=2.0).contains(&t.line_height) {
            return bad("terminal.line_height must be between 0.8 and 2.0");
        }
        if self.vault.auto_lock_minutes > 24 * 60 {
            return bad("vault.auto_lock_minutes must be at most 1440");
        }
        if t.scrollback > 1_000_000 {
            return bad("terminal.scrollback must be at most 1000000");
        }
        if t.font_family.trim().is_empty() {
            return bad("terminal.font_family must not be empty");
        }
        if self.keys.bindings.len() > 200
            || self
                .keys
                .bindings
                .iter()
                .any(|(id, k)| id.is_empty() || id.len() > 64 || k.len() > 64)
        {
            return bad("keys.bindings: at most 200, each id and keys at most 64 characters");
        }
        if !(200..=1600).contains(&self.files.panel_width) {
            return bad("files.panel_width must be between 200 and 1600");
        }
        if !(1..=16).contains(&self.files.transfers_per_session) {
            return bad("files.transfers_per_session must be between 1 and 16");
        }
        if let Some(a) = &self.appearance.accent
            && crate::theme::parse_hex(a).is_none()
        {
            return bad("appearance.accent must be a #rrggbb color");
        }
        Ok(())
    }

    pub fn from_toml(s: &str) -> Result<Self> {
        let c: Self = toml::from_str(s).map_err(|e| Error::Config(e.message().to_string()))?;
        c.validate()?;
        Ok(c)
    }
}

/// Result of loading settings. `warning` is shown in the UI when the file was unusable.
#[derive(Debug, Serialize)]
pub struct Loaded {
    pub config: Config,
    pub warning: Option<String>,
}

/// Load `path`. A missing file gives defaults. An invalid file gives defaults plus a warning,
/// and is copied to `config.toml.bak`; the original is left untouched until the user saves.
pub fn load(path: &Path) -> Loaded {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Loaded {
                config: Config::default(),
                warning: None,
            };
        }
        Err(e) => {
            return Loaded {
                config: Config::default(),
                warning: Some(format!("Could not read settings: {e}")),
            };
        }
    };
    match Config::from_toml(&text) {
        Ok(config) => Loaded {
            config,
            warning: None,
        },
        Err(e) => {
            let bak = path.with_extension("toml.bak");
            let kept = std::fs::copy(path, &bak).is_ok();
            let note = if kept {
                format!(" A copy was kept at {}.", bak.display())
            } else {
                String::new()
            };
            Loaded {
                config: Config::default(),
                warning: Some(format!(
                    "Settings file is invalid, using defaults: {e}.{note}"
                )),
            }
        }
    }
}

pub fn save(path: &Path, config: &Config) -> Result<()> {
    config.validate()?;
    let text = toml::to_string_pretty(config).map_err(|e| Error::Config(e.to_string()))?;
    write_atomic(path, text.as_bytes())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rebound_keys_load_and_are_bounded() {
        let c = Config::from_toml("[keys.bindings]\nnew-tab = \"Ctrl+Shift+G\"\nfind = \"\"\n")
            .unwrap();
        assert_eq!(c.keys.bindings["new-tab"], "Ctrl+Shift+G");
        assert_eq!(c.keys.bindings["find"], "", "cleared");
        assert_eq!(Config::from_toml(&toml::to_string(&c).unwrap()).unwrap(), c);
        let long = format!("[keys.bindings]\nx = \"{}\"\n", "A".repeat(65));
        assert!(Config::from_toml(&long).is_err());
    }

    fn tmp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("terminax-cfg-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d.join("config.toml")
    }

    #[test]
    fn round_trip_is_identical() {
        let p = tmp("rt");
        let mut c = Config::default();
        c.terminal.font_size = 16.5;
        c.terminal.cursor_style = CursorStyle::Bar;
        c.appearance.accent = Some("#c8ff4d".into());
        c.shell.program = Some("/bin/zsh".into());
        save(&p, &c).unwrap();
        let l = load(&p);
        assert!(l.warning.is_none());
        assert_eq!(l.config, c);
        save(&p, &l.config).unwrap();
        assert_eq!(load(&p).config, c);
    }

    #[test]
    fn missing_file_is_defaults_without_warning() {
        let l = load(&tmp("missing").with_file_name("nope.toml"));
        assert_eq!(l.config, Config::default());
        assert!(l.warning.is_none());
    }

    #[test]
    fn file_panel_settings_are_bounded() {
        let c = Config::from_toml("[files]\npanel_width = 500\ndownload_dir = \"/tmp\"\n").unwrap();
        assert_eq!(
            (c.files.panel_width, c.files.transfers_per_session),
            (500, 3)
        );
        for bad in [
            "panel_width = 50",
            "panel_width = 9000",
            "transfers_per_session = 0",
            "transfers_per_session = 99",
        ] {
            assert!(
                Config::from_toml(&format!("[files]\n{bad}\n")).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn partial_file_fills_defaults() {
        let c = Config::from_toml("[terminal]\nfont_size = 18\n").unwrap();
        assert_eq!(c.terminal.font_size, 18.0);
        assert_eq!(c.terminal.scrollback, 10_000);
    }

    #[test]
    fn unknown_key_is_reported() {
        let e = Config::from_toml("[terminal]\nfont_sise = 18\n")
            .unwrap_err()
            .to_string();
        assert!(e.contains("font_sise"), "{e}");
    }

    #[test]
    fn out_of_range_is_rejected() {
        assert!(Config::from_toml("[terminal]\nfont_size = 200\n").is_err());
        assert!(Config::from_toml("[appearance]\naccent = \"red\"\n").is_err());
    }

    #[test]
    fn corrupt_file_falls_back_and_keeps_backup() {
        let p = tmp("corrupt");
        std::fs::write(&p, "this is = = not toml").unwrap();
        let l = load(&p);
        assert_eq!(l.config, Config::default());
        assert!(l.warning.unwrap().contains("invalid"));
        assert_eq!(
            std::fs::read_to_string(p.with_extension("toml.bak")).unwrap(),
            "this is = = not toml"
        );
        assert_eq!(
            std::fs::read_to_string(&p).unwrap(),
            "this is = = not toml",
            "original untouched"
        );
    }
}
