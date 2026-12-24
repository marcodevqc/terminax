use std::time::{Duration, Instant};

use super::*;

/// Every sample of a capture, fed as if it arrived two seconds apart.
fn events(capture: &str) -> Vec<Event> {
    let mut r = Reader::default();
    let t0 = Instant::now();
    capture
        .split_inclusive("@@E\n")
        .enumerate()
        .flat_map(|(i, part)| r.feed(part.as_bytes(), t0 + Duration::from_secs(2 * i as u64)))
        .collect()
}

fn stats(capture: &str) -> Stats {
    match events(capture).pop() {
        Some(Event::Stats(s)) => s,
        other => panic!("no figures: {other:?}"),
    }
}

#[test]
fn figures_from_two_samples_of_a_host() {
    let s = stats(include_str!("fixtures/host.txt"));
    assert_eq!(s.cpu, 15.0, "busy 150 of 1000 jiffies");
    assert_eq!(s.cores, [30.0, 0.0]);
    assert_eq!(
        s.mem,
        Mem {
            used: 8_000_000 * 1024,
            available: 8_000_000 * 1024,
            total: 16_000_000 * 1024
        }
    );
    assert_eq!(
        s.swap,
        Swap {
            used: 500_000 * 1024,
            total: 2_000_000 * 1024
        }
    );
    assert_eq!((s.load, s.uptime), ([0.6, 0.42, 0.31], 12347));
    assert_eq!(
        (s.net_rx, s.net_tx),
        (1_001_000.0, 100_500.0),
        "loopback left out"
    );
    let names: Vec<_> = s
        .ifaces
        .iter()
        .map(|i| (i.name.as_str(), i.rx, i.tx))
        .collect();
    assert_eq!(
        names,
        [("eth0", 1_000_000.0, 100_000.0), ("wlan0", 1000.0, 500.0)]
    );
    let mounts: Vec<_> = s.disks.iter().map(|d| d.mount.as_str()).collect();
    assert_eq!(mounts, ["/", "/boot/efi", "/mnt/nas media"]);
    assert_eq!(s.disks[0].size, 488_000_000 * 1024);
}

#[test]
fn the_first_sample_only_sets_the_base() {
    let host = include_str!("fixtures/host.txt");
    let first = &host[..host.find("@@E\n").unwrap() + 4];
    assert!(events(first).is_empty());
}

#[test]
fn captured_distributions() {
    for (name, capture) in [
        ("debian", include_str!("fixtures/debian.txt")),
        (
            "alpine busybox",
            include_str!("fixtures/alpine-busybox.txt"),
        ),
        ("rhel", include_str!("fixtures/rhel.txt")),
    ] {
        let s = stats(capture);
        assert_eq!(s.cores.len(), 20, "{name}");
        assert!((0.0..=100.0).contains(&s.cpu), "{name}");
        assert!(
            s.mem.total > 30 << 30 && s.mem.used <= s.mem.total,
            "{name}"
        );
        assert!(s.uptime > 0 && s.load[0] >= 0.0, "{name}");
        assert_eq!(
            s.ifaces.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(),
            ["eth0"],
            "{name}"
        );
        // In a container the root is an overlay (left out); the host disk shows once, through
        // its shortest bind mount.
        assert_eq!(s.disks.len(), 1, "{name}: {:?}", s.disks);
        assert!(s.disks[0].mount.starts_with("/etc/"), "{name}");
    }
}

#[test]
fn not_linux_and_bytes_split_anywhere() {
    let mut r = Reader::default();
    assert_eq!(r.feed(b"@@NOTLINUX\n", Instant::now()), [Event::NotLinux]);
    assert!(r.not_linux);
    // One byte at a time gives the same figures as whole samples.
    let host = include_str!("fixtures/host.txt");
    let mut r = Reader::default();
    let t0 = Instant::now();
    let mut seen = Vec::new();
    for (i, b) in host.bytes().enumerate() {
        // Each sample's last byte arrives 2 s after the previous sample's.
        let done = host[..=i].matches("@@E\n").count() as u64;
        seen.extend(r.feed(&[b], t0 + Duration::from_secs(2 * done)));
    }
    assert_eq!(seen, vec![Event::Stats(stats(host))]);
    // CRLF line ends are read too.
    assert_eq!(
        stats(&host.replace('\n', "\r\n").replace("@@E\r\n", "@@E\n")),
        stats(host)
    );
}

#[test]
fn hostile_and_truncated_output() {
    let host = include_str!("fixtures/host.txt");
    // A sample past 256 KiB is dropped whole; the reader carries on.
    let huge = host.replacen(
        "@@M\n",
        &format!("@@M\n{}", "MemJunk: 1 kB\n".repeat(20_000)),
        1,
    );
    assert!(
        events(&huge).is_empty(),
        "the first sample was dropped, so there is no base"
    );
    // Over 512 cores: capped. Numbers that do not parse, and counters that go back.
    let many: String = (0..1000)
        .map(|i| format!("cpu{i} 1 0 1 1 0 0 0 0\n"))
        .collect();
    let weird = host
        .replace("cpu0 600", &format!("{many}cpu0 600"))
        .replace("MemTotal:       16000000", "MemTotal:       banana")
        .replace("eth0: 3000000", "eth0: 10")
        .replace("0.60 0.42 0.31", "NaN -1 inf");
    let s = stats(&weird);
    assert!(s.cores.len() <= MAX_ITEMS);
    assert_eq!(s.mem, Mem::default(), "no total, no memory figures");
    assert_eq!(
        s.ifaces[0].rx, 0.0,
        "a counter that went back counts as nothing"
    );
    assert_eq!(s.load, [0.0; 3]);
    // A line far past the cap is skipped without growing the buffer.
    let mut r = Reader::default();
    assert!(r.feed(&vec![b'x'; 10 << 20], Instant::now()).is_empty());
    assert!(r.line.len() <= MAX_LINE);
    // Garbage, truncation and stray markers never panic.
    for cut in (0..host.len()).step_by(13) {
        let _ = events(&host[..cut]);
        let _ = events(&format!("@@E\n@@D\n{}\n@@S\n@@E\n@@E\n", &host[cut..]));
    }
}

#[test]
fn bunched_samples_use_the_servers_clock() {
    // Both samples at the same instant (after a stall): the uptime difference, 2 s, is used.
    let mut r = Reader::default();
    let now = Instant::now();
    let e = r.feed(include_bytes!("fixtures/host.txt"), now);
    let Some(Event::Stats(s)) = e.last() else {
        panic!("{e:?}")
    };
    assert_eq!(s.net_rx, 1_001_000.0);
}

#[test]
fn the_scripts_are_one_line_without_single_quotes_inside() {
    for script in [SCRIPT, DF_SCRIPT] {
        let inner = script
            .strip_prefix("sh -c '")
            .and_then(|s| s.strip_suffix('\''))
            .unwrap();
        assert!(!inner.contains('\'') && !inner.contains('\n') && !inner.contains('!'));
    }
    assert!(
        !SCRIPT.contains("df"),
        "df must not hold up the other figures"
    );
}

#[test]
fn not_linux_is_reported_once_however_often_it_is_sent() {
    let mut r = Reader::default();
    let got = r.feed("@@NOTLINUX\n".repeat(10_000).as_bytes(), Instant::now());
    assert_eq!(got, [Event::NotLinux]);
    assert!(r.feed(b"@@NOTLINUX\n", Instant::now()).is_empty());
}

/// The disk loop's output gives its disks at once: there is no difference to wait for.
#[test]
fn disks_come_from_their_own_loop_on_the_first_sample() {
    let out = "@@S\n@@D\nFilesystem 1024-blocks Used Available Capacity Mounted on\n\
               tmpfs 1600000 2000 1598000 1% /run\n\
               /dev/nvme0n1p2 488000000 244000000 219000000 53% /\n\
               /dev/sdb1 100 50 50 50% /mnt/My Disk\n@@E\n";
    let mut r = Reader::disks();
    let got = r.feed(out.as_bytes(), Instant::now());
    let [Event::Stats(s)] = &got[..] else {
        panic!("{got:?}")
    };
    let mounts: Vec<_> = s.disks.iter().map(|d| d.mount.as_str()).collect();
    assert_eq!(mounts, ["/", "/mnt/My Disk"]);
    assert_eq!(s.disks[0].used, 244_000_000 * 1024);
    assert!(!s.disks_stale && s.mem.total == 0, "disks alone");
}
