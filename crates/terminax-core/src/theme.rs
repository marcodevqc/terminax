//! Terminal themes: the built-ins and importers for iTerm2, Windows Terminal and base16.
//! Importers either return a complete, valid [`Theme`] or an error, never a partial theme.

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Theme {
    pub id: String,
    pub name: String,
    pub dark: bool,
    pub foreground: String,
    pub background: String,
    pub cursor: String,
    pub selection: String,
    /// ANSI 0–15: black, red, green, yellow, blue, magenta, cyan, white, then the bright set.
    pub ansi: [String; 16],
    /// Accent for the window chrome; `None` derives one from the palette.
    #[serde(default)]
    pub accent: Option<String>,
    #[serde(default)]
    pub builtin: bool,
}

pub fn parse_hex(s: &str) -> Option<[u8; 3]> {
    let h = s.strip_prefix('#').unwrap_or(s);
    if h.len() != 6 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let p = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    Some([p(0)?, p(2)?, p(4)?])
}

fn hex(rgb: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])
}

fn norm(s: &str, field: &str) -> Result<String> {
    parse_hex(s.trim())
        .map(hex)
        .ok_or_else(|| Error::Theme(format!("{field}: '{s}' is not a #rrggbb color")))
}

/// Relative luminance (WCAG) for picking `dark`.
fn luminance(rgb: [u8; 3]) -> f64 {
    let c = |v: u8| {
        let v = v as f64 / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * c(rgb[0]) + 0.7152 * c(rgb[1]) + 0.0722 * c(rgb[2])
}

pub fn slug(name: &str) -> String {
    let s: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let s = s
        .split('-')
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if s.is_empty() { "imported".into() } else { s }
}

impl Theme {
    /// Validate and normalise every color to lowercase `#rrggbb`.
    pub fn normalized(mut self) -> Result<Self> {
        if self.name.trim().is_empty() {
            return Err(Error::Theme("name is empty".into()));
        }
        if self.id.is_empty() {
            self.id = slug(&self.name);
        }
        self.foreground = norm(&self.foreground, "foreground")?;
        self.background = norm(&self.background, "background")?;
        self.cursor = norm(&self.cursor, "cursor")?;
        self.selection = norm(&self.selection, "selection")?;
        for (i, c) in self.ansi.iter_mut().enumerate() {
            *c = norm(c, &format!("ansi {i}"))?;
        }
        if let Some(a) = &self.accent {
            self.accent = Some(norm(a, "accent")?);
        }
        self.dark = luminance(parse_hex(&self.background).unwrap()) < 0.18;
        Ok(self)
    }
}

pub fn builtins() -> Vec<Theme> {
    let mut v: Vec<Theme> =
        serde_json::from_str(include_str!("themes.json")).expect("built-in themes parse");
    for t in &mut v {
        t.builtin = true;
    }
    v
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Iterm2,
    WindowsTerminal,
    Base16,
}

impl Format {
    pub fn from_filename(name: &str) -> Option<Self> {
        let lower = name.to_lowercase();
        if lower.ends_with(".itermcolors") {
            Some(Self::Iterm2)
        } else if lower.ends_with(".json") {
            Some(Self::WindowsTerminal)
        } else if lower.ends_with(".yaml") || lower.ends_with(".yml") {
            Some(Self::Base16)
        } else {
            None
        }
    }
}

/// Import a theme file. `name_hint` (usually the file stem) is used when the file has no name.
pub fn import(format: Format, data: &[u8], name_hint: &str) -> Result<Theme> {
    let t = match format {
        Format::Iterm2 => iterm2(data, name_hint)?,
        Format::WindowsTerminal => windows_terminal(data)?,
        Format::Base16 => base16(data, name_hint)?,
    };
    t.normalized()
}

fn blank(name: &str) -> Theme {
    Theme {
        id: String::new(),
        name: name.to_string(),
        dark: true,
        foreground: String::new(),
        background: String::new(),
        cursor: String::new(),
        selection: String::new(),
        ansi: Default::default(),
        accent: None,
        builtin: false,
    }
}

fn iterm2(data: &[u8], name_hint: &str) -> Result<Theme> {
    let v = plist::Value::from_reader(std::io::Cursor::new(data))
        .map_err(|e| Error::Theme(format!("not a plist: {e}")))?;
    let dict = v
        .as_dictionary()
        .ok_or_else(|| Error::Theme("top level is not a dictionary".into()))?;
    let color = |key: &str| -> Result<String> {
        let d = dict
            .get(key)
            .and_then(|c| c.as_dictionary())
            .ok_or_else(|| Error::Theme(format!("missing '{key}'")))?;
        let comp = |k: &str| -> Result<u8> {
            let f = d
                .get(k)
                .and_then(|x| {
                    x.as_real()
                        .or_else(|| x.as_signed_integer().map(|i| i as f64))
                })
                .ok_or_else(|| Error::Theme(format!("'{key}' has no {k}")))?;
            Ok((f.clamp(0.0, 1.0) * 255.0).round() as u8)
        };
        // shortcut: treats every color space as sRGB; P3 themes come out slightly duller.
        Ok(hex([
            comp("Red Component")?,
            comp("Green Component")?,
            comp("Blue Component")?,
        ]))
    };
    let mut t = blank(name_hint);
    t.foreground = color("Foreground Color")?;
    t.background = color("Background Color")?;
    t.cursor = color("Cursor Color").or_else(|_| color("Foreground Color"))?;
    t.selection = color("Selection Color")?;
    for (i, slot) in t.ansi.iter_mut().enumerate() {
        *slot = color(&format!("Ansi {i} Color"))?;
    }
    Ok(t)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WtScheme {
    name: String,
    foreground: String,
    background: String,
    cursor_color: Option<String>,
    selection_background: Option<String>,
    black: String,
    red: String,
    green: String,
    yellow: String,
    blue: String,
    purple: String,
    cyan: String,
    white: String,
    bright_black: String,
    bright_red: String,
    bright_green: String,
    bright_yellow: String,
    bright_blue: String,
    bright_purple: String,
    bright_cyan: String,
    bright_white: String,
}

fn windows_terminal(data: &[u8]) -> Result<Theme> {
    let s: WtScheme = serde_json::from_slice(data)
        .map_err(|e| Error::Theme(format!("not a Windows Terminal scheme: {e}")))?;
    let mut t = blank(&s.name);
    t.cursor = s.cursor_color.unwrap_or_else(|| s.foreground.clone());
    t.selection = s
        .selection_background
        .unwrap_or_else(|| s.bright_black.clone());
    t.foreground = s.foreground;
    t.background = s.background;
    t.ansi = [
        s.black,
        s.red,
        s.green,
        s.yellow,
        s.blue,
        s.purple,
        s.cyan,
        s.white,
        s.bright_black,
        s.bright_red,
        s.bright_green,
        s.bright_yellow,
        s.bright_blue,
        s.bright_purple,
        s.bright_cyan,
        s.bright_white,
    ];
    Ok(t)
}

/// base16 has a flat `baseXX: "hex"` layout (classic) or the same keys under `palette:`
/// (tinted-theming). Both are read line by line; a YAML library would be overkill.
fn base16(data: &[u8], name_hint: &str) -> Result<Theme> {
    let text = std::str::from_utf8(data).map_err(|_| Error::Theme("file is not UTF-8".into()))?;
    let mut base: [Option<String>; 16] = Default::default();
    let mut name = None;
    for line in text.lines() {
        let line = line.split(" #").next().unwrap_or("").trim();
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let v = v.trim().trim_matches(|c| c == '"' || c == '\'').to_string();
        match k.trim() {
            "scheme" | "name" if name.is_none() && !v.is_empty() => name = Some(v),
            k if k.len() == 6 && k.starts_with("base") => {
                // `base10`..`baseFF` parse fine but are outside the palette; ignore them.
                if let Some(slot) = usize::from_str_radix(&k[4..], 16)
                    .ok()
                    .and_then(|i| base.get_mut(i))
                {
                    *slot = Some(v);
                }
            }
            _ => {}
        }
    }
    let b = |i: usize| {
        base[i]
            .clone()
            .ok_or_else(|| Error::Theme(format!("missing base{i:02X}")))
    };
    let mut t = blank(name.as_deref().unwrap_or(name_hint));
    t.background = b(0x00)?;
    t.foreground = b(0x05)?;
    t.cursor = b(0x05)?;
    t.selection = b(0x02)?;
    // The standard base16-shell mapping.
    let map = [
        0x00, 0x08, 0x0B, 0x0A, 0x0D, 0x0E, 0x0C, 0x05, 0x03, 0x08, 0x0B, 0x0A, 0x0D, 0x0E, 0x0C,
        0x07,
    ];
    for (slot, i) in map.into_iter().enumerate() {
        t.ansi[slot] = b(i)?;
    }
    Ok(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIX: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/themes");

    fn read(name: &str) -> Vec<u8> {
        std::fs::read(format!("{FIX}/{name}")).unwrap()
    }

    #[test]
    fn builtins_are_valid_and_unique() {
        let all = builtins();
        assert!(
            all.len() >= 12,
            "expected about 12 built-ins, got {}",
            all.len()
        );
        let mut ids: Vec<_> = all.iter().map(|t| t.id.clone()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), all.len(), "duplicate theme ids");
        assert!(
            all.iter().any(|t| t.id == "graphite"),
            "default theme missing"
        );
        for t in all {
            let n = t
                .clone()
                .normalized()
                .unwrap_or_else(|e| panic!("{}: {e}", t.id));
            assert_eq!(
                n.dark, t.dark,
                "{}: `dark` disagrees with its background",
                t.id
            );
        }
    }

    #[test]
    fn imports_iterm2() {
        let t = import(Format::Iterm2, &read("dracula.itermcolors"), "Dracula").unwrap();
        assert_eq!(t.name, "Dracula");
        assert_eq!(t.background, "#282a36");
        assert_eq!(t.ansi[1], "#ff5555");
        assert!(t.dark);
    }

    #[test]
    fn imports_windows_terminal() {
        let t = import(Format::WindowsTerminal, &read("one-half-light.json"), "x").unwrap();
        assert_eq!(t.name, "One Half Light");
        assert_eq!(t.id, "one-half-light");
        assert_eq!(t.background, "#fafafa");
        assert_eq!(t.ansi[5], "#a626a4");
        assert!(!t.dark);
    }

    #[test]
    fn imports_base16_classic_and_tinted() {
        let classic = import(Format::Base16, &read("ocean.yaml"), "ocean").unwrap();
        assert_eq!(classic.name, "Ocean");
        assert_eq!(classic.background, "#2b303b");
        assert_eq!(classic.ansi[1], "#bf616a"); // base08
        assert_eq!(classic.ansi[15], "#eff1f5"); // base07
        let tinted = import(Format::Base16, &read("tinted-ocean.yaml"), "x").unwrap();
        assert_eq!(tinted.ansi, classic.ansi);
    }

    #[test]
    fn malformed_files_fail_cleanly() {
        assert!(import(Format::Iterm2, b"not a plist", "x").is_err());
        assert!(import(Format::WindowsTerminal, br#"{"name":"x"}"#, "x").is_err());
        assert!(import(Format::Base16, b"scheme: x\nbase00: \"zzzzzz\"\n", "x").is_err());
        // Out-of-palette keys (base10..baseFF) are ignored, never a panic.
        let mut extra = String::from_utf8(read("ocean.yaml")).unwrap();
        extra.push_str("base10: \"ffffff\"\nbaseFF: \"000000\"\nbaseé: \"x\"\n");
        assert!(import(Format::Base16, extra.as_bytes(), "x").is_ok());
        let mut missing = String::from_utf8(read("ocean.yaml")).unwrap();
        missing = missing.replace("base08", "baseXX");
        assert!(
            import(Format::Base16, missing.as_bytes(), "x")
                .unwrap_err()
                .to_string()
                .contains("base08")
        );
    }

    #[test]
    fn format_from_filename() {
        assert_eq!(Format::from_filename("A.itermcolors"), Some(Format::Iterm2));
        assert_eq!(Format::from_filename("x.yml"), Some(Format::Base16));
        assert_eq!(Format::from_filename("x.txt"), None);
    }

    #[test]
    fn slugs() {
        assert_eq!(slug("Rosé Pine — Moon!"), "ros-pine-moon");
        assert_eq!(slug("!!!"), "imported");
    }
}
