//! PuTTY's saved sessions, from a registry export (`regedit` or `reg export` of [`REG_KEY`],
//! UTF-16 or ANSI). On Windows the app exports the key itself and reads the result here.

use std::collections::HashMap;

use super::{Builder, Plan, Planned, decode, lines};
use crate::profile::{Login, Protocol};

pub const REG_KEY: &str = r"HKEY_CURRENT_USER\Software\SimonTatham\PuTTY\Sessions";

enum Val {
    Str(String),
    Dword(u32),
}

pub fn parse(bytes: &[u8]) -> Result<Plan, String> {
    let text = decode(bytes).ok_or("The file is larger than 4 MB")?;
    let (mut it, _) = lines(&text);
    let head = it.by_ref().map(str::trim).find(|l| !l.is_empty());
    if !matches!(
        head,
        Some("Windows Registry Editor Version 5.00" | "REGEDIT4")
    ) {
        return Err("This is not a registry export (.reg)".into());
    }
    let prefix = format!("{REG_KEY}\\").to_ascii_lowercase();
    let mut sessions: Vec<(String, HashMap<String, Val>)> = Vec::new();
    let mut current = false;
    for line in it {
        let line = line.trim_start();
        if let Some(sect) = line
            .strip_prefix('[')
            .and_then(|l| l.trim_end().strip_suffix(']'))
        {
            let name = sect
                .get(..prefix.len())
                .filter(|p| p.eq_ignore_ascii_case(&prefix))
                .map(|_| &sect[prefix.len()..])
                .filter(|n| !n.is_empty() && !n.contains('\\'));
            current = name.is_some();
            if let Some(n) = name {
                sessions.push((unmunge(n), HashMap::new()));
            }
        } else if current
            && let Some((name, val)) = value(line)
            && let Some((_, vals)) = sessions.last_mut()
        {
            vals.insert(name, val);
        }
    }
    let mut b = Builder::default();
    b.note("PuTTY saves no passwords: you are asked for each one on first connect.");
    for (name, v) in sessions {
        session(&mut b, &name, &v);
    }
    Ok(b.finish())
}

fn session(b: &mut Builder, full: &str, v: &HashMap<String, Val>) {
    if full == "Default Settings" {
        return b.skip(full, "PuTTY's defaults for new sessions, not a server");
    }
    let s = |k: &str| match v.get(k) {
        Some(Val::Str(s)) => s.as_str(),
        _ => "",
    };
    let n = |k: &str, default: u32| match v.get(k) {
        Some(Val::Dword(d)) => *d,
        _ => default,
    };
    let protocol = match s("Protocol") {
        "" | "ssh" => Protocol::Ssh,
        "telnet" => Protocol::Telnet,
        "serial" => return serial(b, full, v),
        other => return b.skip(full, format!("PuTTY {other} sessions are not supported")),
    };
    // PuTTY accepts `user@host` in the host field.
    let (user, host) = match s("HostName").rsplit_once('@') {
        Some((u, h)) => (u, h),
        None => (s("UserName"), s("HostName")),
    };
    if host.trim().is_empty() {
        return b.skip(full, "no host name");
    }
    let (folder, name) = match full.rsplit_once('/') {
        Some((f, n)) if !n.trim().is_empty() => (f, n),
        _ => ("", full),
    };
    let port = u16::try_from(n("PortNumber", 0)).unwrap_or(0);
    let mut p = Planned::new(name, protocol, host, port, user);
    p.folder = folder.to_owned();
    if protocol == Protocol::Ssh {
        p.logins.clear();
        let key = s("PublicKeyFile").trim();
        if !key.is_empty() {
            p.key_path = Some(key.to_owned());
            p.logins.push(Login::Key);
        }
        if n("TryAgent", 1) != 0 {
            p.logins.push(Login::Agent);
        }
        p.logins.push(Login::Password);
    }
    let proxy = match n("ProxyMethod", 0) {
        0 => None,
        1 => Some("SOCKS 4"),
        2 => Some("SOCKS 5"),
        3 => Some("HTTP"),
        4 => Some("Telnet"),
        5 => Some("a local command"),
        _ => Some("SSH"),
    };
    let (ph, pp) = (s("ProxyHost").trim(), n("ProxyPort", 1080));
    match proxy {
        // PuTTY's SOCKS 5 is a Proxy Route; the password, if any, is asked on first connect.
        Some("SOCKS 5") if !ph.is_empty() && (1..=65535).contains(&pp) => {
            p.route = crate::profile::Route::Socks5 {
                host: ph.to_owned(),
                port: pp as u16,
                user: s("ProxyUsername").trim().to_owned(),
                own_tor: false,
            };
        }
        Some(kind) => p.notes.push(format!(
            "Its {kind} proxy ({ph}:{pp}) is not imported: Terminax routes through SOCKS5 or Tor only{}",
            if kind == "a local command" {
                ", and never runs a program named in a Profile"
            } else {
                ""
            }
        )),
        None => {}
    }
    b.add(p);
}

/// `"Name"="text"` or `"Name"=dword:0000002a`; other value kinds are ignored.
fn value(line: &str) -> Option<(String, Val)> {
    let (name, rest) = quoted(line.strip_prefix('"')?)?;
    let rest = rest.trim_start().strip_prefix('=')?.trim();
    let val = if let Some(r) = rest.strip_prefix('"') {
        Val::Str(quoted(r)?.0)
    } else {
        Val::Dword(u32::from_str_radix(rest.strip_prefix("dword:")?.trim(), 16).ok()?)
    };
    Some((name, val))
}

/// The text up to the closing quote, with `\\` and `\"` unescaped, and what follows it.
fn quoted(s: &str) -> Option<(String, &str)> {
    let mut out = String::new();
    let mut chars = s.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return Some((out, &s[i + 1..])),
            '\\' => out.push(chars.next()?.1),
            c => out.push(c),
        }
    }
    None
}

/// PuTTY escapes session names with `%XX`; the bytes are UTF-8, or else Windows' ANSI.
fn unmunge(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = b
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match (b[i], hex) {
            (b'%', Some(x)) => {
                out.push(x);
                i += 3;
            }
            (c, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    match String::from_utf8(out) {
        Ok(s) => s,
        Err(e) => e.into_bytes().iter().map(|&b| b as char).collect(),
    }
}

/// A PuTTY serial session (its `Serial*` settings) as a Serial Profile.
fn serial(b: &mut Builder, full: &str, v: &HashMap<String, Val>) {
    use crate::serial::{FlowControl, Parity, SerialSpec};
    let s = |k: &str| match v.get(k) {
        Some(Val::Str(s)) => s.as_str(),
        _ => "",
    };
    let n = |k: &str, default: u32| match v.get(k) {
        Some(Val::Dword(d)) => *d,
        _ => default,
    };
    let line = s("SerialLine").trim();
    if line.is_empty() {
        return b.skip(full, "no serial line");
    }
    let (folder, name) = match full.rsplit_once('/') {
        Some((f, n)) if !n.trim().is_empty() => (f, n),
        _ => ("", full),
    };
    let mut p = Planned::new(name, Protocol::Serial, line, 0, "");
    p.folder = folder.to_owned();
    p.port = 0;
    p.logins.clear();
    let parity = match n("SerialParity", 0) {
        1 => Parity::Odd,
        2 => Parity::Even,
        0 => Parity::None,
        _ => {
            p.notes
                .push("Mark and space parity are not offered: imported without parity".into());
            Parity::None
        }
    };
    let flow = match n("SerialFlowControl", 1) {
        0 => FlowControl::None,
        2 => FlowControl::RtsCts,
        3 => {
            p.notes
                .push("DSR/DTR flow control is not offered: imported without flow control".into());
            FlowControl::None
        }
        _ => FlowControl::XonXoff,
    };
    // PuTTY stores stop bits in halves: 2 is one, 3 is one and a half, 4 is two.
    let stop_bits = match n("SerialStopHalfbits", 2) {
        4 => 2,
        3 => {
            p.notes
                .push("1.5 stop bits are not offered: imported with 1".into());
            1
        }
        _ => 1,
    };
    let spec = SerialSpec {
        port: line.to_owned(),
        baud: n("SerialSpeed", 9600),
        data_bits: u8::try_from(n("SerialDataBits", 8)).unwrap_or(8),
        parity,
        stop_bits,
        flow,
        ..Default::default()
    };
    if spec.validate().is_err() {
        return b.skip(
            full,
            "its serial line is not a device, or its settings are out of range",
        );
    }
    p.serial = Some(spec);
    b.add(p);
}
