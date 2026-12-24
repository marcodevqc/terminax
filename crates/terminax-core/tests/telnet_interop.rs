//! Telnet interop: `terminax-core` against busybox telnetd in a container. Run with
//! `scripts/conformance/telnet-interop.sh`; without `TERMINAX_INTEROP` the test returns at once.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use terminax_core::flow::Flow;
use terminax_core::session::{Event, Size, TerminalSession};
use terminax_core::ssh;
use terminax_core::telnet;

/// Read until `needle` shows up in the output; returns everything read.
fn until(rx: &Receiver<Event>, seen: &mut String, needle: &str) {
    let end = Instant::now() + Duration::from_secs(15);
    while !seen.contains(needle) {
        match rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
            Ok(Event::Data(d)) => seen.push_str(&String::from_utf8_lossy(&d)),
            Ok(Event::Exit(_)) => panic!("ended before {needle:?}; output: {seen}"),
            Err(_) => panic!("no {needle:?} within 15 s; output: {seen}"),
        }
    }
}

#[test]
fn login_window_size_resize_and_exit() {
    if std::env::var_os("TERMINAX_INTEROP").is_none() {
        eprintln!("skipped: run scripts/conformance/telnet-interop.sh");
        return;
    }
    let (tx, rx) = mpsc::channel();
    let size = Size {
        cols: 120,
        rows: 40,
    };
    let mut s = ssh::runtime()
        .block_on(telnet::connect(
            &terminax_core::net::Via::Direct,
            "127.0.0.1",
            2323,
            size,
            Arc::new(Flow::default()),
            move |e| drop(tx.send(e)),
        ))
        .expect("connect");
    let mut out = String::new();
    until(&rx, &mut out, "login: ");
    s.write(b"alice\r").unwrap();
    until(&rx, &mut out, "Password: ");
    s.write(b"interop-pw\r").unwrap();
    // NAWS told the server our size before the shell started.
    s.write(b"stty size; echo M$((6*7))\r").unwrap();
    until(&rx, &mut out, "M42");
    assert!(out.contains("40 120"), "window size not sent: {out}");
    // A resize reaches the running shell.
    s.resize(Size {
        cols: 100,
        rows: 30,
    })
    .unwrap();
    std::thread::sleep(Duration::from_millis(200));
    out.clear();
    s.write(b"stty size; echo N$((6*7))\r").unwrap();
    until(&rx, &mut out, "N42");
    assert!(out.contains("30 100"), "resize not sent: {out}");
    // 0xFF is Telnet's command byte: ours must reach the shell as one byte (escaped on the
    // wire), and the server's must reach us as one.
    out.clear();
    s.write(b"echo -n 'x\xffy' | od -An -tx1; echo O$((6*7))\r")
        .unwrap();
    until(&rx, &mut out, "O42");
    assert!(out.contains("78 ff 79"), "our 0xFF was mangled: {out}");
    let mut raw = Vec::new();
    s.write(b"printf 'a\\377b\\n'; echo P$((6*7))\r").unwrap();
    let end = Instant::now() + Duration::from_secs(15);
    while !String::from_utf8_lossy(&raw).contains("P42\r") {
        match rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
            Ok(Event::Data(d)) => raw.extend(d),
            other => panic!("{other:?}; output: {}", String::from_utf8_lossy(&raw)),
        }
    }
    assert!(
        raw.windows(3).any(|w| w == b"a\xffb"),
        "the server's 0xFF was mangled: {raw:?}"
    );

    // Full-screen programs see the size, and a resize while they run. TERM only for them.
    // Back at the prompt after one, busybox asks where the cursor is (ESC[6n) and takes the next
    // input as the answer: reply as a terminal would.
    let back_at_prompt = |s: &mut telnet::TelnetSession, out: &mut String| {
        until(&rx, out, "$ \x1b[6n");
        s.write(b"\x1b[1;1R").unwrap();
        out.clear();
    };
    out.clear();
    s.write(b"rm -f /tmp/v1 /tmp/v2; echo Q$((6*7))\r").unwrap();
    until(&rx, &mut out, "Q42");
    s.write(
        b"TERM=xterm vim -u NONE -N -c 'call writefile([&lines.\" \".&columns], \"/tmp/v1\")'\r",
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(800));
    s.resize(Size { cols: 90, rows: 25 }).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    s.write(b"\x1b:call writefile([&lines.\" \".&columns], \"/tmp/v2\")\r:q!\r")
        .unwrap();
    out.clear();
    back_at_prompt(&mut s, &mut out);
    s.write(b"cat /tmp/v1 /tmp/v2; echo R$((6*7))\r").unwrap();
    until(&rx, &mut out, "R42");
    assert!(
        out.contains("30 100\r\n25 90"),
        "vim saw the wrong size: {out}"
    );

    let mut raw = Vec::new();
    s.write(b"TERM=xterm htop\r").unwrap();
    let end = Instant::now() + Duration::from_secs(15);
    while !String::from_utf8_lossy(&raw).contains("Quit") {
        match rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
            Ok(Event::Data(d)) => raw.extend(d),
            other => panic!("{other:?}; output: {}", String::from_utf8_lossy(&raw)),
        }
    }
    std::thread::sleep(Duration::from_millis(300));
    while rx.try_recv().is_ok() {}
    s.resize(Size { cols: 70, rows: 20 }).unwrap();
    raw.clear();
    let end = Instant::now() + Duration::from_millis(2500);
    while let Ok(e) = rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
        if let Event::Data(d) = e {
            raw.extend(d);
        }
    }
    let redraw = String::from_utf8_lossy(&raw).into_owned();
    // Every cursor move of its redraw (ESC[row;colH) stays inside 20 rows by 70 columns, and it
    // reaches the last row and the last column.
    let moves: Vec<(u16, u16)> = redraw
        .split("\x1b[")
        .skip(1)
        .filter_map(|m| {
            let (rc, _) = m.split_once('H')?;
            let (r, c) = rc.split_once(';')?;
            Some((r.parse().ok()?, c.parse().ok()?))
        })
        .collect();
    assert!(!moves.is_empty(), "htop did not redraw: {redraw:?}");
    assert_eq!(moves.iter().map(|m| m.0).max(), Some(20), "rows: {moves:?}");
    assert_eq!(
        moves.iter().map(|m| m.1).max(),
        Some(70),
        "columns: {moves:?}"
    );
    s.write(b"q").unwrap();
    out.clear();
    back_at_prompt(&mut s, &mut out);

    s.write(b"exit\r").unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        match rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
            Ok(Event::Exit(_)) => break,
            Ok(Event::Data(_)) => {}
            Err(_) => panic!("the Session did not end after exit"),
        }
    }
}

/// Telnet through a SOCKS5 proxy with a login (ADR 0013).
#[test]
fn through_a_socks5_proxy() {
    if std::env::var_os("TERMINAX_INTEROP").is_none() {
        return;
    }
    let (tx, rx) = mpsc::channel();
    let via = terminax_core::net::Via::Socks5 {
        host: "127.0.0.1".into(),
        port: 1081,
        login: Some((
            "proxyuser".into(),
            zeroize::Zeroizing::new("proxy-pw".into()),
        )),
    };
    let size = Size { cols: 80, rows: 24 };
    let mut s = ssh::runtime()
        .block_on(telnet::connect(
            &via,
            "127.0.0.1",
            2323,
            size,
            Arc::new(Flow::default()),
            move |e| drop(tx.send(e)),
        ))
        .expect("connect through the proxy");
    let mut out = String::new();
    until(&rx, &mut out, "login: ");
    s.write(b"alice\r").unwrap();
    until(&rx, &mut out, "Password: ");
    s.write(b"interop-pw\r").unwrap();
    s.write(b"echo V$((6*7))\r").unwrap();
    until(&rx, &mut out, "V42");
}
