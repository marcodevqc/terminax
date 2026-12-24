use super::*;
use std::sync::mpsc as std_mpsc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const SIZE: Size = Size { cols: 80, rows: 24 };

#[test]
fn accepted_options_are_agreed_once() {
    let mut c = Codec::new(SIZE);
    let d = c.decode(&[
        IAC, DO, SGA, IAC, WILL, ECHO, IAC, DO, BINARY, IAC, WILL, SGA,
    ]);
    assert_eq!(
        d.reply,
        [
            IAC, WILL, SGA, IAC, DO, ECHO, IAC, WILL, BINARY, IAC, DO, SGA
        ]
    );
    assert!(d.data.is_empty());
    // Asked again: already agreed, so no answer (no loops).
    assert!(c.decode(&[IAC, DO, SGA, IAC, WILL, ECHO]).reply.is_empty());
    // Withdrawn once, acknowledged once.
    assert_eq!(c.decode(&[IAC, WONT, ECHO]).reply, [IAC, DONT, ECHO]);
    assert!(c.decode(&[IAC, WONT, ECHO]).reply.is_empty());
}

#[test]
fn other_options_are_refused() {
    let mut c = Codec::new(SIZE);
    // LINEMODE (34) and NEW-ENVIRON (39) asked of us; STATUS (5) offered.
    let d = c.decode(&[IAC, DO, 34, IAC, DO, 39, IAC, WILL, 5]);
    assert_eq!(d.reply, [IAC, WONT, 34, IAC, WONT, 39, IAC, DONT, 5]);
    // A DONT for something we never did is not answered.
    assert!(c.decode(&[IAC, DONT, 34]).reply.is_empty());
}

#[test]
fn window_size_is_sent_when_asked_and_on_every_resize() {
    let mut c = Codec::new(SIZE);
    assert!(
        c.resize(Size {
            cols: 100,
            rows: 30
        })
        .is_empty(),
        "not asked yet"
    );
    let d = c.decode(&[IAC, DO, NAWS]);
    assert_eq!(
        d.reply,
        [IAC, WILL, NAWS, IAC, SB, NAWS, 0, 100, 0, 30, IAC, SE]
    );
    // 255 columns: the size byte equal to IAC is doubled.
    assert_eq!(
        c.resize(Size {
            cols: 255,
            rows: 50
        }),
        [IAC, SB, NAWS, 0, IAC, IAC, 0, 50, IAC, SE]
    );
}

#[test]
fn terminal_type_is_xterm() {
    let mut c = Codec::new(SIZE);
    c.decode(&[IAC, DO, TTYPE]);
    let d = c.decode(&[IAC, SB, TTYPE, 1, IAC, SE]);
    let mut want = vec![IAC, SB, TTYPE, 0];
    want.extend(b"XTERM-256COLOR");
    want.extend([IAC, SE]);
    assert_eq!(d.reply, want);
}

#[test]
fn data_is_unescaped_and_padding_dropped() {
    let mut c = Codec::new(SIZE);
    let d = c.decode(b"a\xff\xffb\r\0c\r\nd");
    assert_eq!(d.data, b"a\xffb\rc\r\nd");
    // Split anywhere, the same result.
    let mut c = Codec::new(SIZE);
    let mut data = Vec::new();
    for b in b"a\xff\xffb\r\0c" {
        data.extend(c.decode(&[*b]).data);
    }
    assert_eq!(data, b"a\xffb\rc");
    // In binary mode a NUL after CR is data.
    let mut c = Codec::new(SIZE);
    c.decode(&[IAC, WILL, BINARY]);
    assert_eq!(c.decode(b"\r\0").data, b"\r\0");
}

#[test]
fn keyboard_bytes_are_escaped() {
    let mut c = Codec::new(SIZE);
    assert_eq!(c.encode(b"ls\r"), b"ls\r\0");
    assert_eq!(c.encode(b"a\r\nb\xff"), b"a\r\nb\xff\xff");
    c.decode(&[IAC, DO, BINARY]);
    assert_eq!(c.encode(b"x\r"), b"x\r", "binary mode sends CR as is");
}

#[test]
fn an_endless_subnegotiation_is_cut_off() {
    let mut c = Codec::new(SIZE);
    let mut bytes = vec![IAC, SB, 39];
    bytes.extend(std::iter::repeat_n(b'x', MAX_SB + 10));
    assert!(c.decode(&bytes).broken);
    // Within the cap it is fine, and an escaped IAC inside does not end it.
    let mut c = Codec::new(SIZE);
    let d = c.decode(&[IAC, SB, 39, IAC, IAC, 1, IAC, SE, b'k']);
    assert!(!d.broken);
    assert_eq!(d.data, b"k");
}

#[test]
fn random_bytes_never_panic() {
    // A small xorshift: deterministic, no dependency.
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    for _ in 0..2_000 {
        let mut c = Codec::new(SIZE);
        let len = (x % 600) as usize;
        let bytes: Vec<u8> = (0..len)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                // Plenty of IAC and command bytes, which is where the states are.
                if x.is_multiple_of(3) {
                    240 + (x % 16) as u8
                } else {
                    x as u8
                }
            })
            .collect();
        for chunk in bytes.chunks(1 + (x % 7) as usize) {
            c.decode(chunk);
        }
        c.encode(&bytes);
        c.resize(Size {
            cols: x as u16,
            rows: (x >> 16) as u16,
        });
    }
}

/// A scripted server on loopback: the Session negotiates, sizes, echoes and hangs up.
#[test]
fn a_session_talks_to_a_server() {
    let rt = runtime();
    let listener = rt.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
    let port = listener.local_addr().unwrap().port();
    let (got_tx, got) = std_mpsc::channel::<Vec<u8>>();
    rt.spawn(async move {
        let (mut s, _) = listener.accept().await.unwrap();
        s.write_all(&[IAC, DO, NAWS, IAC, WILL, ECHO])
            .await
            .unwrap();
        s.write_all(b"login: ").await.unwrap();
        let mut all = Vec::new();
        let mut buf = [0u8; 256];
        // Read until the typed line has arrived, then say goodbye.
        while !all.ends_with(b"me\r\0") {
            let n = s.read(&mut buf).await.unwrap();
            if n == 0 {
                break;
            }
            all.extend(&buf[..n]);
        }
        s.write_all(b"bye\r\n").await.unwrap();
        got_tx.send(all).unwrap();
    });

    let (ev_tx, events) = std_mpsc::channel::<Event>();
    let flow = Arc::new(Flow::default());
    let mut session = rt
        .block_on(connect(
            &Via::Direct,
            "127.0.0.1",
            port,
            SIZE,
            flow,
            move |e| {
                let _ = ev_tx.send(e);
            },
        ))
        .unwrap();
    let mut out = Vec::new();
    while !out.ends_with(b"login: ") {
        match events.recv_timeout(Duration::from_secs(5)).unwrap() {
            Event::Data(d) => out.extend(d),
            Event::Exit(_) => panic!("ended early"),
        }
    }
    session
        .resize(Size {
            cols: 120,
            rows: 40,
        })
        .unwrap();
    session.write(b"me\r").unwrap();
    let sent = got.recv_timeout(Duration::from_secs(5)).unwrap();
    let mut want = vec![IAC, WILL, NAWS, IAC, SB, NAWS, 0, 80, 0, 24, IAC, SE];
    want.extend([IAC, DO, ECHO]);
    want.extend([IAC, SB, NAWS, 0, 120, 0, 40, IAC, SE]);
    want.extend(b"me\r\0");
    assert_eq!(sent, want);
    let mut rest = Vec::new();
    while let Event::Data(d) = events.recv_timeout(Duration::from_secs(5)).unwrap() {
        rest.extend(d);
    }
    assert_eq!(rest, b"bye\r\n");
    session.close();
}

#[test]
fn a_refused_connection_says_so() {
    let rt = runtime();
    // Bind and drop: nothing listens on this port any more.
    let port = rt
        .block_on(TcpListener::bind("127.0.0.1:0"))
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let e = rt
        .block_on(connect(
            &Via::Direct,
            "127.0.0.1",
            port,
            SIZE,
            Arc::new(Flow::default()),
            |_| {},
        ))
        .err()
        .unwrap();
    assert!(e.to_string().contains("refused"), "{e}");
}

#[test]
fn a_name_that_does_not_exist_says_so() {
    // `.invalid` never resolves (RFC 2606).
    let e = runtime()
        .block_on(connect(
            &Via::Direct,
            "no-such-host.invalid",
            23,
            SIZE,
            Arc::new(Flow::default()),
            |_| {},
        ))
        .err()
        .unwrap();
    assert!(e.to_string().contains("was not found"), "{e}");
}

#[test]
fn close_ends_the_reader_even_when_the_server_is_silent() {
    let rt = runtime();
    let listener = rt.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
    let port = listener.local_addr().unwrap().port();
    let (held_tx, held) = std_mpsc::channel();
    rt.spawn(async move {
        // Accept and keep the socket open without ever writing.
        let (s, _) = listener.accept().await.unwrap();
        let _ = held_tx.send(());
        tokio::time::sleep(Duration::from_secs(30)).await;
        drop(s);
    });
    let (ev_tx, events) = std_mpsc::channel::<Event>();
    let mut session = rt
        .block_on(connect(
            &Via::Direct,
            "127.0.0.1",
            port,
            SIZE,
            Arc::new(Flow::default()),
            move |e| {
                let _ = ev_tx.send(e);
            },
        ))
        .unwrap();
    held.recv_timeout(Duration::from_secs(5)).unwrap();
    session.close();
    // The reader thread ends (after an Exit), which drops its event sender.
    let end = std::time::Instant::now() + Duration::from_secs(2);
    loop {
        match events.recv_timeout(end.saturating_duration_since(std::time::Instant::now())) {
            Ok(_) => {}
            Err(std_mpsc::RecvTimeoutError::Disconnected) => break,
            Err(std_mpsc::RecvTimeoutError::Timeout) => panic!("the reader is still running"),
        }
    }
}
