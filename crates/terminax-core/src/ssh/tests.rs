use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use zeroize::Zeroizing;

use super::fixture::{self, Fixture, PASSWORD, USER};
use super::*;

fn known(f: &Fixture) -> KnownHost {
    KnownHost {
        host: "127.0.0.1".into(),
        port: f.addr.port(),
        key: openssh_line(&f.key),
    }
}

fn open(
    f: &Fixture,
    known: Option<KnownHost>,
    password: Option<&str>,
) -> (std::result::Result<SshSession, Failure>, Receiver<Event>) {
    let (tx, rx) = mpsc::channel();
    let opts = Options {
        target: Target {
            host: "127.0.0.1".into(),
            port: f.addr.port(),
            user: USER.into(),
        },
        known,
        password: password.map(|p| Zeroizing::new(p.to_owned())),
        size: Size {
            cols: 100,
            rows: 30,
        },
        flow: Arc::new(Flow::default()),
    };
    let r = RUNTIME.block_on(connect(
        opts,
        |_| {},
        move |e| {
            let _ = tx.send(e);
        },
    ));
    (r, rx)
}

/// Collect output until `want` shows up (or time runs out); also returns an Exit if one came.
fn read_until(rx: &Receiver<Event>, want: &str) -> (String, Option<Option<u32>>) {
    let mut out = String::new();
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(Event::Data(d)) => out.push_str(&String::from_utf8_lossy(&d)),
            Ok(Event::Exit(c)) => return (out, Some(c)),
            Err(_) => {}
        }
        if !want.is_empty() && out.contains(want) {
            break;
        }
    }
    (out, None)
}

#[test]
fn password_login_echo_and_pty() {
    let f = fixture::start(1);
    let (s, rx) = open(&f, Some(known(&f)), Some(PASSWORD));
    let mut s = s.expect("connects");
    assert!(read_until(&rx, "ready").0.contains("ready"));
    s.write(b"hello").unwrap();
    assert!(read_until(&rx, "hello").0.contains("hello"));
    assert_eq!(*f.seen.term.lock().unwrap(), "xterm-256color");
    assert_eq!(f.seen.sizes.lock().unwrap()[0], (100, 30));
}

#[test]
fn resize_reaches_the_server() {
    let f = fixture::start(2);
    let (s, rx) = open(&f, Some(known(&f)), Some(PASSWORD));
    let mut s = s.unwrap();
    read_until(&rx, "ready");
    s.resize(Size {
        cols: 132,
        rows: 43,
    })
    .unwrap();
    let end = Instant::now() + Duration::from_secs(5);
    while f.seen.sizes.lock().unwrap().len() < 2 && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(f.seen.sizes.lock().unwrap().last(), Some(&(132, 43)));
}

#[test]
fn remote_exit_code_is_reported() {
    let f = fixture::start(3);
    let (s, rx) = open(&f, Some(known(&f)), Some(PASSWORD));
    let mut s = s.unwrap();
    read_until(&rx, "ready");
    s.write(b"exit 7").unwrap();
    assert_eq!(read_until(&rx, "").1, Some(Some(7)));
}

#[test]
fn wrong_password_fails_without_leaking_it() {
    let f = fixture::start(4);
    let secret = "hunter2-do-not-print";
    let (s, _) = open(&f, Some(known(&f)), Some(secret));
    let err = s.err().expect("refused");
    assert_eq!(err, Failure::AuthFailed);
    let shown = format!("{err} {err:?} {}", serde_json::to_string(&err).unwrap());
    assert!(!shown.contains(secret), "password leaked: {shown}");
}

#[test]
fn unknown_host_is_reported_before_any_credential() {
    let f = fixture::start(5);
    let (s, _) = open(&f, None, Some(PASSWORD));
    match s.err().expect("not trusted") {
        Failure::UnknownHost {
            key_type,
            fingerprint: fp,
            key,
        } => {
            assert_eq!(key_type, "ssh-ed25519");
            assert_eq!(fp, fingerprint(&f.key));
            assert!(fp.starts_with("SHA256:"));
            assert_eq!(key, openssh_line(&f.key));
        }
        other => panic!("expected UnknownHost, got {other:?}"),
    }
    assert_eq!(
        f.seen.auths(),
        0,
        "no credential may be sent to an unverified host"
    );
}

#[test]
fn changed_host_key_is_a_hard_failure() {
    let f = fixture::start(6);
    let impostor = fixture::start(7);
    let stale = KnownHost {
        port: f.addr.port(),
        ..known(&impostor)
    };
    let (s, _) = open(&f, Some(stale), Some(PASSWORD));
    match s.err().expect("blocked") {
        Failure::ChangedHost {
            fingerprint: fp,
            known_fingerprint,
            ..
        } => {
            assert_eq!(fp, fingerprint(&f.key));
            assert_eq!(known_fingerprint, fingerprint(&impostor.key));
        }
        other => panic!("expected ChangedHost, got {other:?}"),
    }
    assert_eq!(f.seen.auths(), 0);
}

#[test]
fn no_password_asks_for_one_after_the_host_check() {
    let f = fixture::start(8);
    let (s, _) = open(&f, Some(known(&f)), None);
    assert_eq!(s.err(), Some(Failure::NeedPassword));
    assert_eq!(f.seen.auths(), 0);
}

#[test]
fn closed_port_is_unreachable() {
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let (tx, _rx) = mpsc::channel();
    let opts = Options {
        target: Target {
            host: "127.0.0.1".into(),
            port,
            user: USER.into(),
        },
        known: None,
        password: None,
        size: Size { cols: 80, rows: 24 },
        flow: Arc::new(Flow::default()),
    };
    let r = RUNTIME.block_on(connect(opts, |_| {}, move |e| drop(tx.send(e))));
    assert!(matches!(r.err(), Some(Failure::Unreachable { .. })));
}

/// Against a real OpenSSH server: `TERMINAX_SSH_SMOKE=host:port:user:password cargo test -- --ignored`.
#[test]
#[ignore]
fn real_openssh_smoke() {
    let spec =
        std::env::var("TERMINAX_SSH_SMOKE").expect("TERMINAX_SSH_SMOKE=host:port:user:password");
    let [host, port, user, pw] = spec.splitn(4, ':').collect::<Vec<_>>()[..] else {
        panic!("bad spec")
    };
    let port: u16 = port.parse().unwrap();
    let go = |known: Option<KnownHost>| {
        let (tx, rx) = mpsc::channel();
        let opts = Options {
            target: Target {
                host: host.into(),
                port,
                user: user.into(),
            },
            known,
            password: Some(Zeroizing::new(pw.into())),
            size: Size { cols: 90, rows: 25 },
            flow: Arc::new(Flow::default()),
        };
        (
            RUNTIME.block_on(connect(opts, |_| {}, move |e| drop(tx.send(e)))),
            rx,
        )
    };
    let Err(Failure::UnknownHost { key, .. }) = go(None).0 else {
        panic!("first contact must ask for trust")
    };
    let (s, rx) = go(Some(KnownHost {
        host: host.into(),
        port,
        key,
    }));
    let mut s = s.expect("logs in");
    s.write(b"echo T=$TERM C=$COLUMNS; exit 3\n").unwrap();
    let (out, exit) = read_until(&rx, "");
    assert!(out.contains("T=xterm-256color C=90"), "{out}");
    assert_eq!(exit, Some(Some(3)));
}

#[test]
fn close_hangs_up_and_ends_the_reader() {
    let f = fixture::start(9);
    let (s, rx) = open(&f, Some(known(&f)), Some(PASSWORD));
    let mut s = s.unwrap();
    read_until(&rx, "ready");
    s.close();
    assert!(s.write(b"late").is_err());
    assert!(
        read_until(&rx, "").1.is_some(),
        "the connection must end after close"
    );
}
