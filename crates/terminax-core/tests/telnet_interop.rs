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
