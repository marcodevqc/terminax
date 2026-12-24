//! FTP directory listings: `MLSD` facts, and `LIST` in the Unix and DOS formats (ADR 0010).
//! Names stay bytes. Entries that would leave the folder (`.`, `..`, a `/`, a NUL) are dropped;
//! a line in no format we know is shown as a plain file named by the line.

use crate::sftp::{Entry, Kind};

/// Longest name kept from a line we could not parse.
pub(super) const MAX_NAME: usize = 1024;

const MONTHS: [&[u8]; 12] = [
    b"jan", b"feb", b"mar", b"apr", b"may", b"jun", b"jul", b"aug", b"sep", b"oct", b"nov", b"dec",
];

/// Seconds since the epoch for a UTC date, or `None` for an impossible one.
#[cfg(test)]
pub(super) fn civil(y: i64, m: u32, d: u32, h: u32, mi: u32) -> u32 {
    try_civil(y, m, d, h, mi).unwrap_or(0)
}

fn try_civil(y: i64, m: u32, d: u32, h: u32, mi: u32) -> Option<u32> {
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || h > 23 || mi > 59 {
        return None;
    }
    // Howard Hinnant's days_from_civil.
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    u32::try_from(days * 86_400 + h as i64 * 3600 + mi as i64 * 60).ok()
}

fn year_of(t: u32) -> i64 {
    // Inverse of the above, years only.
    let z = t as i64 / 86_400 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    yoe + era * 400 + i64::from(mp >= 10)
}

fn num<T: std::str::FromStr>(b: &[u8]) -> Option<T> {
    std::str::from_utf8(b).ok()?.parse().ok()
}

/// A name we can join to the folder's path without leaving it.
pub(super) fn usable(name: &[u8]) -> bool {
    !name.is_empty()
        && name != b"."
        && name != b".."
        && !name.iter().any(|c| matches!(c, b'/' | b'\r' | b'\n' | 0))
}

fn plain(line: &[u8]) -> Entry {
    let mut name: Vec<u8> = line
        .iter()
        .copied()
        .filter(|c| !c.is_ascii_control())
        .collect();
    name.truncate(MAX_NAME);
    Entry {
        name,
        kind: Kind::File,
        size: 0,
        modified: None,
        mode: None,
        target: None,
    }
}

/// `LIST` lines; `now` places dates that carry a time instead of a year.
pub(super) fn parse_list(lines: &[Vec<u8>], now: u32) -> Vec<Entry> {
    lines
        .iter()
        .filter_map(|l| {
            let l = l.strip_suffix(b"\r").unwrap_or(l);
            if l.trim_ascii().is_empty() || l.starts_with(b"total ") {
                return None;
            }
            let e = unix(l, now).or_else(|| dos(l)).unwrap_or_else(|| plain(l));
            usable(&e.name).then_some(e)
        })
        .collect()
}

/// Words of `l` with where each starts.
fn words(l: &[u8]) -> Vec<(usize, &[u8])> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < l.len() {
        while i < l.len() && l[i] == b' ' {
            i += 1;
        }
        let start = i;
        while i < l.len() && l[i] != b' ' {
            i += 1;
        }
        if i > start {
            out.push((start, &l[start..i]));
        }
    }
    out
}

fn mode_bits(p: &[u8]) -> Option<u32> {
    if p.len() < 10 {
        return None;
    }
    let mut m = 0;
    for (i, &c) in p[1..10].iter().enumerate() {
        let bit = 1 << (8 - i);
        m |= match c {
            b'-' | b'S' | b'T' => 0,
            b'r' | b'w' | b'x' | b's' | b't' => bit,
            _ => return None,
        };
    }
    for (i, special) in [(3, 0o4000), (6, 0o2000), (9, 0o1000)] {
        if matches!(p[i], b's' | b'S' | b't' | b'T') {
            m |= special;
        }
    }
    Some(m)
}

fn unix(l: &[u8], now: u32) -> Option<Entry> {
    let w = words(l);
    let perms = w.first()?.1;
    let kind = match perms.first()? {
        b'-' => Kind::File,
        b'd' => Kind::Dir,
        b'l' => Kind::Link,
        b'b' | b'c' | b'p' | b's' => Kind::Other,
        _ => return None,
    };
    let mode = mode_bits(perms)?;
    // The month is the anchor: owner and group may be missing, names may hold spaces.
    let mi = (2..w.len().saturating_sub(2)).find(|&i| {
        MONTHS.contains(&w[i].1.to_ascii_lowercase().as_slice()) && num::<u64>(w[i - 1].1).is_some()
    })?;
    let size = num::<u64>(w[mi - 1].1).unwrap_or(0);
    let month = MONTHS
        .iter()
        .position(|m| *m == w[mi].1.to_ascii_lowercase())? as u32
        + 1;
    let day = num::<u32>(w[mi + 1].1)?;
    let (when_at, when) = w[mi + 2];
    let modified =
        if let Some((h, m)) = when.split(|&c| c == b':').collect::<Vec<_>>().split_first() {
            match m {
                [m] => {
                    let (h, m) = (num::<u32>(h)?, num::<u32>(m)?);
                    let y = year_of(now);
                    try_civil(y, month, day, h, m).map(|t| {
                        if t > now.saturating_add(86_400) {
                            try_civil(y - 1, month, day, h, m).unwrap_or(t)
                        } else {
                            t
                        }
                    })
                }
                _ => try_civil(num(when)?, month, day, 0, 0),
            }
        } else {
            None
        };
    let rest = l.get(when_at + when.len() + 1..)?;
    let (name, target) = match kind {
        Kind::Link => match rest.windows(4).position(|x| x == b" -> ") {
            Some(i) => (&rest[..i], Some(rest[i + 4..].to_vec())),
            None => (rest, None),
        },
        _ => (rest, None),
    };
    Some(Entry {
        name: name.to_vec(),
        kind,
        size,
        modified,
        mode: Some(mode),
        target,
    })
}

fn dos(l: &[u8]) -> Option<Entry> {
    let w = words(l);
    let (_, date) = *w.first()?;
    let (_, time) = *w.get(1)?;
    let (at, what) = *w.get(2)?;
    let d: Vec<&[u8]> = date.split(|&c| c == b'-').collect();
    let [m, day, y] = d.as_slice() else {
        return None;
    };
    let y: i64 = num(y)?;
    let y = match y {
        0..=69 => 2000 + y,
        70..=99 => 1900 + y,
        _ => y,
    };
    let (hm, pm) = match time.len().checked_sub(2).map(|i| time.split_at(i)) {
        Some((hm, b"AM")) => (hm, false),
        Some((hm, b"PM")) => (hm, true),
        _ => (time, false),
    };
    let (h, mi) = hm.split_at(hm.iter().position(|&c| c == b':')?);
    let h: u32 = num(h)?;
    let h = match (h, pm, time.ends_with(b"M")) {
        (12, false, true) => 0,
        (12, true, _) => 12,
        (h, true, _) => h + 12,
        (h, _, _) => h,
    };
    let modified = try_civil(y, num(m)?, num(day)?, h, num(&mi[1..])?);
    let (kind, size) = if what == b"<DIR>" {
        (Kind::Dir, 0)
    } else {
        (Kind::File, num(what)?)
    };
    // One or more spaces after the size or <DIR>, then the name.
    let mut i = at + what.len();
    while l.get(i) == Some(&b' ') {
        i += 1;
    }
    Some(Entry {
        name: l.get(i..)?.to_vec(),
        kind,
        size,
        modified,
        mode: None,
        target: None,
    })
}

/// `YYYYMMDDHHMMSS[.sss]` in UTC, as `MLSD` and `MDTM` give times.
pub(super) fn stamp(v: &[u8]) -> Option<u32> {
    let v = v.get(..14)?;
    let n = |r: std::ops::Range<usize>| num::<u32>(&v[r]);
    try_civil(num(&v[..4])?, n(4..6)?, n(6..8)?, n(8..10)?, n(10..12)?)?
        .checked_add(n(12..14).filter(|s| *s < 60)?)
}

/// `MLSD` lines (RFC 3659): `fact=value;...; name`.
pub(super) fn parse_mlsd(lines: &[Vec<u8>]) -> Vec<Entry> {
    lines
        .iter()
        .filter_map(|l| mlsd(l.strip_suffix(b"\r").unwrap_or(l)))
        .filter(|e| usable(&e.name))
        .collect()
}

pub(super) fn mlsd(l: &[u8]) -> Option<Entry> {
    let sp = l.iter().position(|&c| c == b' ')?;
    let (facts, name) = (&l[..sp], &l[sp + 1..]);
    let mut e = Entry {
        name: name.to_vec(),
        kind: Kind::File,
        size: 0,
        modified: None,
        mode: None,
        target: None,
    };
    for f in facts.split(|&c| c == b';') {
        let Some(eq) = f.iter().position(|&c| c == b'=') else {
            continue;
        };
        let (k, v) = (f[..eq].to_ascii_lowercase(), &f[eq + 1..]);
        match k.as_slice() {
            b"type" => {
                e.kind = match v.to_ascii_lowercase().as_slice() {
                    b"file" => Kind::File,
                    b"dir" => Kind::Dir,
                    b"cdir" | b"pdir" => return None,
                    b"os.unix=symlink" | b"os.unix=slink" => Kind::Link,
                    t if t.starts_with(b"os.unix=slink:") => Kind::Link,
                    _ => Kind::Other,
                }
            }
            b"size" => e.size = num(v).unwrap_or(0),
            b"modify" => e.modified = stamp(v),
            b"unix.mode" => {
                e.mode = std::str::from_utf8(v)
                    .ok()
                    .and_then(|s| u32::from_str_radix(s, 8).ok())
                    .map(|m| m & 0o7777)
            }
            _ => {}
        }
    }
    Some(e)
}

#[cfg(test)]
#[path = "list_tests.rs"]
mod tests;
