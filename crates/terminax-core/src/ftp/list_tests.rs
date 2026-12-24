use super::*;
use crate::sftp::Kind;

// 2026-06-15 12:00:00 UTC: "now" for lines that carry a time instead of a year.
const NOW: u32 = 1_781_524_800;

fn one(line: &[u8]) -> Entry {
    let mut v = parse_list(&[line.to_vec()], NOW);
    assert_eq!(v.len(), 1, "{:?}", String::from_utf8_lossy(line));
    v.remove(0)
}

#[test]
fn unix_listings_from_real_servers() {
    // vsftpd
    let e = one(b"-rw-r--r--    1 1000     1000       123456 Mar 03  2024 report final.pdf");
    assert_eq!(
        (e.name.as_slice(), e.kind, e.size),
        (&b"report final.pdf"[..], Kind::File, 123456)
    );
    assert_eq!(e.mode, Some(0o644));
    assert_eq!(e.modified, Some(civil(2024, 3, 3, 0, 0)));
    // ProFTPD, a time instead of a year: this year, or last year if that would be the future.
    let e = one(b"drwxr-x---   2 ftp      ftp          4096 Jun  1 09:30 logs");
    assert_eq!(
        (e.kind, e.mode, e.modified),
        (Kind::Dir, Some(0o750), Some(civil(2026, 6, 1, 9, 30)))
    );
    let e = one(b"-rw-r--r--   1 ftp      ftp             1 Dec 24 23:59 old");
    assert_eq!(e.modified, Some(civil(2025, 12, 24, 23, 59)));
    // Pure-FTPd, a link
    let e =
        one(b"lrwxrwxrwx    1 0          0                11 Jan  2  2023 current -> releases/42");
    assert_eq!((e.name.as_slice(), e.kind), (&b"current"[..], Kind::Link));
    assert_eq!(e.target.as_deref(), Some(&b"releases/42"[..]));
    // FileZilla Server: no group, setuid bits
    let e = one(b"-rwsr-xr-t 1 ftp 77 Feb 29 2024 tool");
    assert_eq!((e.size, e.mode), (77, Some(0o5755)));
    // Names that are not UTF-8 stay bytes; leading spaces in a name survive.
    let e = one(b"-rw-r--r-- 1 u g 5 Jan  1  2020   caf\xe9.txt");
    assert_eq!(e.name, b"  caf\xe9.txt");
}

#[test]
fn dos_listings_from_iis() {
    let e = one(b"03-14-24  09:05PM       <DIR>          My Documents");
    assert_eq!(
        (e.name.as_slice(), e.kind),
        (&b"My Documents"[..], Kind::Dir)
    );
    assert_eq!(e.modified, Some(civil(2024, 3, 14, 21, 5)));
    let e = one(b"12-01-1999  12:00AM              1048576 a.bin");
    assert_eq!(
        (e.kind, e.size, e.modified),
        (Kind::File, 1048576, Some(civil(1999, 12, 1, 0, 0)))
    );
}

fn m(line: &[u8]) -> Entry {
    parse_mlsd(&[line.to_vec()]).remove(0)
}

#[test]
fn mlsd_facts() {
    let e = m(b"type=file;size=42;modify=20240303101112;UNIX.mode=0640; a b.txt");
    assert_eq!(
        (e.name.as_slice(), e.kind, e.size, e.mode),
        (&b"a b.txt"[..], Kind::File, 42, Some(0o640))
    );
    assert_eq!(e.modified, Some(civil(2024, 3, 3, 10, 11) + 12));
    assert_eq!(m(b"Type=dir;Modify=20240101000000.123; d").kind, Kind::Dir);
    assert_eq!(m(b"type=OS.unix=symlink;size=3; l").kind, Kind::Link);
    assert!(parse_mlsd(&[b"type=cdir; .".to_vec(), b"type=pdir; ..".to_vec()]).is_empty());
}

#[test]
fn noise_and_hostile_lines() {
    let lines: Vec<Vec<u8>> = [
        &b"total 48"[..],
        b"",
        b"-rw-r--r-- 1 u g 5 Jan 1 2020 .",
        b"drwxr-xr-x 1 u g 5 Jan 1 2020 ..",
        b"-rw-r--r-- 1 u g 5 Jan 1 2020 ../../etc/passwd",
        b"-rw-r--r-- 1 u g 5 Jan 1 2020 a\0b",
    ]
    .map(|l| l.to_vec())
    .into();
    assert!(parse_list(&lines, NOW).is_empty());
    // Not a listing format we know: shown as a plain file named by the line, control characters gone.
    let e = one(b"weird \x1b[31mthing\x07");
    assert_eq!(
        (e.name.as_slice(), e.kind, e.size),
        (&b"weird [31mthing"[..], Kind::File, 0)
    );
    // Missing fields, absurd sizes and dates never panic.
    for l in [
        &b"-rw-r--r--"[..],
        b"-rw-r--r-- 1 u g",
        b"-rw-r--r-- 1 u g 99999999999999999999999 Jan 1 2020 x",
        b"-rw-r--r-- 1 u g 5 Foo 99 99:99 x",
        b"99-99-99  99:99PM <DIR> x",
        b"type=file;size=-1;modify=99999999999999; x",
    ] {
        let _ = parse_list(&[l.to_vec()], NOW);
        let _ = parse_mlsd(&[l.to_vec()]);
    }
    let huge = vec![b'a'; 1 << 20];
    assert_eq!(parse_list(&[huge], NOW)[0].name.len(), MAX_NAME);
}
