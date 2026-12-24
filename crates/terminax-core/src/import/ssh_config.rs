//! OpenSSH's `~/.ssh/config`. Every `Host` name without a pattern becomes a Profile, with its
//! settings resolved the way `ssh` does: blocks in file order, the first value of each keyword
//! wins. `Match` blocks never apply. Files named by `Include` come from the caller
//! ([`read_include`] reads them from disk), so the parser itself stays pure.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::{Builder, MAX_FILE, Plan, Planned, decode, lines};
use crate::profile::{Login, Protocol};

/// Deepest `Include` followed, as in OpenSSH.
pub const MAX_DEPTH: usize = 8;
/// Most files one `Include` pattern reads.
const MAX_MATCHES: usize = 256;
/// Most host names and settings kept, so resolving stays quick on any input.
const MAX_KEPT: usize = 20_000;
/// Most Host names turned into Profiles.
const MAX_HOSTS: usize = 1000;
/// Most `Include` patterns followed in all, nested ones counted.
const MAX_INCLUDES: usize = 1000;

/// What is left to read: bytes of included files, and names plus settings kept.
struct Budget {
    bytes: usize,
    kept: usize,
    includes: usize,
}

impl Budget {
    fn take(&mut self, n: usize, b: &mut Builder) -> bool {
        if n > self.kept {
            self.kept = 0;
            b.note("The config is very large: only its first part was read.");
            return false;
        }
        self.kept -= n;
        true
    }
}

/// The user's home folder and local user name, for `~`, `%d` and `%u`.
pub struct Env<'a> {
    pub home: &'a str,
    pub user: &'a str,
}

/// Every file an `Include` names, with its contents, reading no more than the byte budget
/// given (plus one byte, so a file past it shows). `pattern` is an absolute path that may hold
/// `*` and `?`.
pub type Includer<'a> = dyn FnMut(&str, usize) -> Vec<(String, Vec<u8>)> + 'a;

struct Block {
    /// `None`: before any `Host` line, which applies to every host.
    hosts: Option<Vec<String>>,
    /// A `Match` block, never applied.
    matched: bool,
    settings: Vec<(String, String)>,
}

const USED: [&str; 7] = [
    "hostname",
    "port",
    "user",
    "identityfile",
    "identitiesonly",
    "proxyjump",
    // Only to say it was left out: it is never run (ADR 0013).
    "proxycommand",
];

pub fn parse(main: &[u8], env: &Env, include: &mut Includer) -> Plan {
    let mut b = Builder::default();
    b.note("ssh config holds no passwords: you are asked for each one on first connect.");
    let mut blocks = vec![Block {
        hosts: None,
        matched: false,
        settings: Vec::new(),
    }];
    let mut budget = Budget {
        bytes: MAX_FILE,
        kept: MAX_KEPT,
        includes: MAX_INCLUDES,
    };
    read(main, 0, env, include, &mut blocks, &mut b, &mut budget);

    // Literal names, in order; patterns are listed as skipped, once each.
    let mut aliases: Vec<String> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for h in blocks.iter().filter_map(|x| x.hosts.as_ref()).flatten() {
        if !seen.insert(h.to_ascii_lowercase()) {
            continue;
        }
        if h.contains(['*', '?', '!']) {
            b.skip(h, "a pattern for many hosts, not one server");
        } else if aliases.len() < MAX_HOSTS {
            aliases.push(h.clone());
        } else {
            b.note("Only the first 1000 Host names are imported.");
        }
    }
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut jumps = Vec::new();
    for alias in &aliases {
        let s = resolve(&blocks, alias);
        let (p, jump) = planned(alias, &s, env, None);
        if let Some(i) = b.add(p) {
            index.insert(alias.to_ascii_lowercase(), i);
            if let Some(j) = jump {
                jumps.push((i, j));
            }
        }
    }
    // Jump Hosts: a name with its own Host block is that Profile; any other gets one.
    for (i, hops) in jumps {
        let mut each = hops.split(',').map(str::trim);
        let first = each.next().unwrap_or_default();
        let rest = each.count();
        let (user, host, port) = hop(first);
        let j = match index.get(&host.to_ascii_lowercase()) {
            Some(&j) if user.is_none() && port.is_none() => Some(j),
            _ => {
                let s = resolve(&blocks, host);
                let (mut p, _) = planned(host, &s, env, Some((user, port)));
                p.name = first.to_owned();
                p.notes
                    .push("Made from a ProxyJump; its own ProxyJump is not followed".into());
                b.add(p)
            }
        };
        let name = b.plan.profiles[i].name.clone();
        match j {
            Some(j) if b.set_jump(i, j) => {
                if rest > 0 {
                    b.plan.profiles[i].notes.push(format!(
                        "Its ProxyJump goes through {} hosts; only the first, {first}, is used",
                        rest + 1
                    ));
                }
            }
            _ => b.plan.profiles[i].notes.push(format!(
                "Its ProxyJump {first} could not be used for {name}"
            )),
        }
    }
    b.finish()
}

/// Lines of one file into `blocks`, following `Include`.
fn read(
    bytes: &[u8],
    depth: usize,
    env: &Env,
    include: &mut Includer,
    blocks: &mut Vec<Block>,
    b: &mut Builder,
    budget: &mut Budget,
) {
    let Some(text) = decode(bytes) else {
        return b.note("A config file over 4 MB was not read.");
    };
    let (it, long) = lines(&text);
    b.plan.ignored += long;
    for line in it {
        let Some((key, args)) = words(line) else {
            continue;
        };
        match key.as_str() {
            "host" if !budget.take(args.len() + 1, b) => return,
            "host" => blocks.push(Block {
                hosts: Some(args),
                matched: false,
                settings: Vec::new(),
            }),
            "match" if !budget.take(1, b) => return,
            "match" => {
                b.note("Match blocks are not imported.");
                blocks.push(Block {
                    hosts: Some(Vec::new()),
                    matched: true,
                    settings: Vec::new(),
                });
            }
            "include" if depth >= MAX_DEPTH => {
                b.note("Includes nested more than 8 deep were not read.");
            }
            "include" => {
                let open = blocks.last().map(|x| (x.hosts.clone(), x.matched));
                for arg in args {
                    if budget.includes == 0 {
                        b.note("Only the first 1000 Includes were followed.");
                        break;
                    }
                    budget.includes -= 1;
                    let pattern = expand(&arg, env, None, None);
                    let pattern = if Path::new(&pattern).is_absolute() {
                        pattern
                    } else {
                        format!("{}/.ssh/{pattern}", env.home)
                    };
                    for (_, data) in include(&pattern, budget.bytes) {
                        if data.len() > budget.bytes {
                            b.note("Included files past 4 MB in all were not read.");
                            break;
                        }
                        budget.bytes -= data.len();
                        read(&data, depth + 1, env, include, blocks, b, budget);
                    }
                }
                // Lines after the Include belong to the block it sat in, as in OpenSSH.
                if let Some((hosts, matched)) = open {
                    if !budget.take(hosts.as_ref().map_or(1, |h| h.len() + 1), b) {
                        return;
                    }
                    blocks.push(Block {
                        hosts,
                        matched,
                        settings: Vec::new(),
                    });
                }
            }
            k if USED.contains(&k) => {
                if !budget.take(1, b) {
                    return;
                }
                if let (Some(block), Some(v)) = (blocks.last_mut(), args.into_iter().next()) {
                    block.settings.push((key, v));
                }
            }
            _ => b.plan.ignored += 1,
        }
    }
}

/// Settings for `host`: the first value of each keyword among the blocks that apply, and every
/// `IdentityFile` in order.
fn resolve(blocks: &[Block], host: &str) -> (HashMap<String, String>, Vec<String>) {
    let mut first = HashMap::new();
    let mut ids = Vec::new();
    for block in blocks {
        let applies = !block.matched
            && block.hosts.as_ref().is_none_or(|hs| {
                let hit = |p: &str| wild(p, host);
                hs.iter().any(|p| !p.starts_with('!') && hit(p))
                    && !hs.iter().any(|p| p.strip_prefix('!').is_some_and(hit))
            });
        if !applies {
            continue;
        }
        for (k, v) in &block.settings {
            if k == "identityfile" {
                ids.push(v.clone());
            } else {
                first.entry(k.clone()).or_insert_with(|| v.clone());
            }
        }
    }
    (first, ids)
}

type Hop<'a> = (Option<&'a str>, Option<u16>);

/// The Profile for `alias` and its raw ProxyJump, if any. `hop_over`: user and port given in a
/// ProxyJump, which win over the config's.
fn planned(
    alias: &str,
    (s, ids): &(HashMap<String, String>, Vec<String>),
    env: &Env,
    hop_over: Option<Hop>,
) -> (Planned, Option<String>) {
    let get = |k: &str| s.get(k).map(String::as_str);
    let host = get("hostname").map_or(alias.to_owned(), |h| expand(h, env, Some(alias), None));
    let (over_user, over_port) = hop_over.unwrap_or_default();
    let user = over_user.or(get("user")).unwrap_or(env.user);
    let mut notes = Vec::new();
    let port = match over_port {
        Some(p) => p,
        None => match get("port").map(str::parse::<u16>) {
            Some(Ok(p)) if p > 0 => p,
            Some(_) => {
                notes.push("Its Port is not a number; 22 is used".to_owned());
                22
            }
            None => 22,
        },
    };
    if get("proxycommand").is_some_and(|c| !c.eq_ignore_ascii_case("none")) {
        notes.push(
            "Its ProxyCommand is not imported: Terminax never runs a program named in a Profile; set a SOCKS5 or Tor route instead"
                .to_owned(),
        );
    }
    let mut p = Planned::new(alias, Protocol::Ssh, &host, port, user);
    p.notes = notes;
    p.logins.clear();
    let key = ids.iter().find(|k| !k.eq_ignore_ascii_case("none"));
    if let Some(k) = key {
        p.key_path = Some(expand(k, env, Some(&host), Some(user)));
        p.logins.push(Login::Key);
        if ids.len() > 1 {
            p.notes
                .push("Only its first IdentityFile is imported".to_owned());
        }
    }
    if !get("identitiesonly").is_some_and(|v| v.eq_ignore_ascii_case("yes")) {
        p.logins.push(Login::Agent);
    }
    p.logins.push(Login::Password);
    let jump = get("proxyjump")
        .filter(|j| !j.eq_ignore_ascii_case("none"))
        .map(str::to_owned);
    (p, jump)
}

/// `[user@]host[:port]` or `ssh://[user@]host[:port]`.
fn hop(s: &str) -> (Option<&str>, &str, Option<u16>) {
    let s = s.strip_prefix("ssh://").unwrap_or(s);
    let (user, rest) = match s.rsplit_once('@') {
        Some((u, r)) => (Some(u), r),
        None => (None, s),
    };
    let (host, port) = match rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
        Some((h, p)) => (h, p.strip_prefix(':')),
        None => match rest.rsplit_once(':') {
            Some((h, p)) if !h.contains(':') => (h, Some(p)),
            _ => (rest, None),
        },
    };
    (user, host, port.and_then(|p| p.parse().ok()))
}

/// `~` and the tokens `%d` (home), `%u` (local user), `%h` (host), `%r` (remote user), `%%`.
fn expand(s: &str, env: &Env, host: Option<&str>, remote: Option<&str>) -> String {
    let s = match s.strip_prefix('~') {
        Some(r) if r.is_empty() || r.starts_with('/') => format!("{}{r}", env.home),
        _ => s.to_owned(),
    };
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('d') => out.push_str(env.home),
            Some('u') => out.push_str(env.user),
            Some('h') if host.is_some() => out.push_str(host.unwrap_or_default()),
            Some('r') if remote.is_some() => out.push_str(remote.unwrap_or_default()),
            Some('%') => out.push('%'),
            Some(o) => {
                out.push('%');
                out.push(o);
            }
            None => out.push('%'),
        }
    }
    out
}

/// The keyword (lower case) and its arguments, quotes removed; `None` for blank and comments.
fn words(line: &str) -> Option<(String, Vec<String>)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let split = line.find(|c: char| c.is_whitespace() || c == '=')?;
    let key = line[..split].to_ascii_lowercase();
    let rest = line[split..].trim_start();
    let rest = rest.strip_prefix('=').unwrap_or(rest);
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    for c in rest.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    args.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        args.push(cur);
    }
    Some((key, args))
}

/// `*` and `?` matching, ASCII case ignored, as for host names.
fn wild(pattern: &str, text: &str) -> bool {
    let (p, t) = (pattern.as_bytes(), text.as_bytes());
    let (mut i, mut j) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while j < t.len() {
        if i < p.len() && (p[i] == b'?' || p[i].eq_ignore_ascii_case(&t[j])) {
            i += 1;
            j += 1;
        } else if i < p.len() && p[i] == b'*' {
            star = Some((i, j));
            i += 1;
        } else if let Some((si, sj)) = star {
            i = si + 1;
            j = sj + 1;
            star = Some((si, sj + 1));
        } else {
            return false;
        }
    }
    p[i..].iter().all(|&c| c == b'*')
}

/// Read the files an `Include` pattern names from disk: `*` and `?` in any part of the path,
/// matches in name order, regular files only, `left` bytes in all (see [`Includer`]). Network
/// and device paths are never opened (see [`super::local`]).
pub fn read_include(pattern: &str, left: usize) -> Vec<(String, Vec<u8>)> {
    if !super::local(pattern) {
        return Vec::new();
    }
    let mut found = vec![PathBuf::new()];
    for part in Path::new(pattern).components() {
        let part = part.as_os_str().to_string_lossy();
        let mut next = Vec::new();
        for dir in &found {
            if !part.contains(['*', '?']) {
                next.push(dir.join(&*part));
                continue;
            }
            let Ok(rd) = std::fs::read_dir(dir) else {
                continue;
            };
            let mut names: Vec<_> = rd
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                // Like glob(3): a leading dot is only matched by a leading dot.
                .filter(|n| wild(&part, n) && (!n.starts_with('.') || part.starts_with('.')))
                .collect();
            names.sort();
            next.extend(names.into_iter().map(|n| dir.join(n)));
        }
        next.truncate(MAX_MATCHES);
        found = next;
    }
    let mut left = left;
    let mut out = Vec::new();
    for p in found.into_iter().filter(|p| p.is_file()) {
        use std::io::Read;
        let mut data = Vec::new();
        let Ok(f) = std::fs::File::open(&p) else {
            continue;
        };
        if f.take(left as u64 + 1).read_to_end(&mut data).is_err() {
            continue;
        }
        let over = data.len() > left;
        left = left.saturating_sub(data.len());
        out.push((p.to_string_lossy().into_owned(), data));
        if over {
            break;
        }
    }
    out
}
