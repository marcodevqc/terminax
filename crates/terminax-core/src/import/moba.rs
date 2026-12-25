//! MobaXterm's sessions: an `.mxtsessions` export, or the `[Bookmarks]` sections of
//! `MobaXterm.ini`. Each session is `name=#icon#kind%host%port%user%...`; the fields past the
//! user were learned from exports (ADR 0002) and are only trusted when they look right.

use super::{Builder, Plan, Planned, decode, lines};
use crate::profile::{Login, Protocol};

/// Where an SSH session's private key sits among its `%` fields, counting the kind as 0.
const SSH_KEY: usize = 14;
/// An SSH session's gateway (Jump Host): host, port and user.
const SSH_GATEWAY: [usize; 3] = [8, 9, 10];

pub fn parse(bytes: &[u8]) -> Result<Plan, String> {
    let text = decode(bytes).ok_or("The file is larger than 4 MB")?;
    let (it, _) = lines(&text);
    let mut b = Builder::default();
    b.note(
        "MobaXterm's saved passwords are encrypted with a secret of that computer and are not \
         imported: you are asked for each one on first connect.",
    );
    let mut in_bookmarks = false;
    let mut seen = false;
    let mut folder = String::new();
    for line in it {
        let line = line.trim();
        if let Some(sect) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            let lower = sect.to_ascii_lowercase();
            in_bookmarks = lower == "bookmarks" || lower.starts_with("bookmarks_");
            seen |= in_bookmarks;
            folder.clear();
            continue;
        }
        if !in_bookmarks {
            continue;
        }
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        match key.trim() {
            "SubRep" => folder = val.trim().replace('\\', "/"),
            "ImgNum" => {}
            name => session(&mut b, name, val.trim(), &folder),
        }
    }
    if !seen {
        return Err("No MobaXterm sessions found (no [Bookmarks] section)".into());
    }
    Ok(b.finish())
}

fn session(b: &mut Builder, name: &str, val: &str, folder: &str) {
    // `#icon#kind%fields...#terminal settings#...`
    let Some(fields) = val.strip_prefix('#').and_then(|v| v.split('#').nth(1)) else {
        return b.skip(name, "not a MobaXterm session line");
    };
    let f: Vec<&str> = fields.split('%').collect();
    let at = |i: usize| f.get(i).copied().unwrap_or_default().trim();
    let protocol = match at(0) {
        "0" => Protocol::Ssh,
        "1" => Protocol::Telnet,
        "6" => Protocol::Ftp,
        // SFTP is an SSH server: its Profile opens the File Panel over SSH.
        "7" => Protocol::Ssh,
        "4" => Protocol::Rdp,
        "5" => Protocol::Vnc,
        kind => {
            let what = match kind {
                "2" => "Rsh",
                "3" => "XDMCP",
                "8" => "serial",
                "9" => "file",
                "10" => "local shell",
                "11" => "browser",
                "12" => "Mosh",
                _ => "this kind of",
            };
            if kind == "8" {
                // shortcut: no published layout for MobaXterm's serial fields (ADR 0002: no decompiling), so
                // only the port name is known; import the settings once a public description exists.
                return b.skip(name, "MobaXterm keeps serial settings in an unpublished layout: create it as a Serial Profile");
            }
            return b.skip(name, format!("{what} sessions are not supported"));
        }
    };
    if at(1).is_empty() {
        return b.skip(name, "no host name");
    }
    let port = at(2).parse().unwrap_or(0);
    // VNC has no user name; its fourth field is something else.
    let user = if protocol == Protocol::Vnc { "" } else { at(3) };
    let mut p = Planned::new(name, protocol, at(1), port, user);
    p.folder = folder.to_owned();
    match at(0) {
        "0" => {
            let key = at(SSH_KEY);
            if looks_like_key(key) {
                p.key_path = Some(key.to_owned());
                p.logins = vec![Login::Key, Login::Password];
                if key.starts_with('_') {
                    p.notes.push(format!(
                        "Its key path {key} uses a MobaXterm folder name; locate the file when importing"
                    ));
                }
            }
        }
        "6" => p
            .notes
            .push("Imported as plain FTP: if the server uses FTPS, change the protocol".into()),
        "7" => p
            .notes
            .push("An SFTP session, imported as SSH: its File Panel browses the same files".into()),
        _ => {}
    }
    let gateway = if at(0) == "0" {
        let [h, port, u] = SSH_GATEWAY.map(at);
        let port = port.parse::<u16>().ok().filter(|&n| n > 0);
        (!h.is_empty() && !h.contains(char::is_whitespace) && port.is_some())
            .then(|| (h.to_owned(), port.unwrap_or(22), u.to_owned()))
    } else {
        None
    };
    let Some(i) = b.add(p) else {
        return;
    };
    if let Some((h, port, u)) = gateway {
        let mut g = Planned::new(&format!("{h} (gateway)"), Protocol::Ssh, &h, port, &u);
        g.folder = folder.to_owned();
        g.notes.push(format!("The SSH gateway of {name}"));
        if let Some(j) = b.add(g)
            && !b.set_jump(i, j)
        {
            b.plan.profiles[i]
                .notes
                .push(format!("Its SSH gateway {h} could not be used"));
        }
    }
}

fn looks_like_key(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    !s.is_empty()
        && (s.contains(['\\', '/']) || [".ppk", ".pem", ".key"].iter().any(|e| lower.ends_with(e)))
}
