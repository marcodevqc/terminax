use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use zeroize::Zeroizing;

use super::fixture::{self, CODE, Fixture, PASSWORD, USER};
use super::*;

const ED25519: &str = include_str!("testkeys/ed25519");
const ECDSA: &str = include_str!("testkeys/ecdsa");
const RSA: &str = include_str!("testkeys/rsa");
const ENCRYPTED: &str = include_str!("testkeys/encrypted");

fn known(f: &Fixture) -> KnownHost {
    KnownHost {
        host: "127.0.0.1".into(),
        port: f.addr.port(),
        key: openssh_line(&f.key),
    }
}

/// One connection attempt: what the Profile and Vault provide, and the user's scripted answers
/// (`None` cancels). Every prompt shown is recorded.
struct Try {
    known: Option<KnownHost>,
    methods: Vec<Login>,
    password: Option<&'static str>,
    key: Option<(&'static str, Option<&'static str>)>,
    agent: Option<std::path::PathBuf>,
    answers: Vec<Option<(Vec<&'static str>, bool)>>,
    /// Jump Hosts ahead of the destination, outermost first.
    jumps: Vec<Hop>,
    x11: Option<Arc<crate::x11::X11>>,
}

/// A Jump Host hop for `f`: trusted, with its password saved.
fn jump(f: &Fixture) -> Hop {
    Hop {
        target: Target {
            host: "127.0.0.1".into(),
            port: f.addr.port(),
            user: USER.into(),
        },
        known: Some(known(f)),
        methods: vec![Login::Password],
        password: Some(Zeroizing::new(PASSWORD.into())),
        key: None,
    }
}

impl Try {
    fn new(f: &Fixture, methods: &[Login]) -> Self {
        Try {
            known: Some(known(f)),
            methods: methods.to_vec(),
            password: None,
            key: None,
            agent: None,
            answers: Vec::new(),
            jumps: Vec::new(),
            x11: None,
        }
    }
}

struct Outcome {
    result: std::result::Result<Connected, Failure>,
    prompts: Vec<Prompt>,
    events: Receiver<Event>,
}

fn run(f: &Fixture, t: Try) -> Outcome {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let answers = Arc::new(Mutex::new(t.answers.into_iter()));
    let log = asked.clone();
    let prompter: Prompter = Arc::new(move |p| {
        log.lock().unwrap().push(p);
        let a = answers
            .lock()
            .unwrap()
            .next()
            .flatten()
            .map(|(v, save)| Answer {
                values: v
                    .into_iter()
                    .map(|s| Zeroizing::new(s.to_owned()))
                    .collect(),
                save,
            });
        Box::pin(async move { a })
    });
    let (tx, rx) = mpsc::channel();
    let dest = Hop {
        target: Target {
            host: "127.0.0.1".into(),
            port: f.addr.port(),
            user: USER.into(),
        },
        known: t.known,
        methods: t.methods,
        password: t.password.map(|p| Zeroizing::new(p.into())),
        key: t.key.map(|(text, pass)| KeyMaterial {
            id: "k1".into(),
            name: "test key".into(),
            text: Zeroizing::new(text.into()),
            passphrase: pass.map(|p| Zeroizing::new(p.into())),
        }),
    };
    let opts = Options {
        route: Default::default(),
        hops: t.jumps.into_iter().chain([dest]).collect(),
        agent_socket: t.agent,
        prompter,
        size: Size {
            cols: 100,
            rows: 30,
        },
        flow: Arc::new(Flow::default()),
        x11: t.x11.map(Ok),
    };
    let result = RUNTIME.block_on(connect(opts, |_| {}, move |e| drop(tx.send(e))));
    let prompts = asked.lock().unwrap().clone();
    Outcome {
        result,
        prompts,
        events: rx,
    }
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

fn connected(o: Outcome) -> (Connected, Receiver<Event>) {
    match o.result {
        Ok(c) => (c, o.events),
        Err(e) => panic!("expected a Session, got {e:?}"),
    }
}

#[test]
fn saved_password_logs_in_with_echo_and_pty() {
    let f = fixture::start(1);
    let mut t = Try::new(&f, &[Login::Password]);
    t.password = Some(PASSWORD);
    let o = run(&f, t);
    assert!(o.prompts.is_empty(), "a saved password needs no prompt");
    let (mut c, rx) = connected(o);
    assert_eq!(c.method, Login::Password);
    assert!(read_until(&rx, "ready").0.contains("ready"));
    c.session.write(b"hello").unwrap();
    assert!(read_until(&rx, "hello").0.contains("hello"));
    assert_eq!(*f.seen.term.lock().unwrap(), "xterm-256color");
    assert_eq!(f.seen.sizes.lock().unwrap()[0], (100, 30));
}

#[test]
fn resize_reaches_the_server() {
    let f = fixture::start(2);
    let mut t = Try::new(&f, &[Login::Password]);
    t.password = Some(PASSWORD);
    let (mut c, rx) = connected(run(&f, t));
    read_until(&rx, "ready");
    c.session
        .resize(Size {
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
    let mut t = Try::new(&f, &[Login::Password]);
    t.password = Some(PASSWORD);
    let (mut c, rx) = connected(run(&f, t));
    read_until(&rx, "ready");
    c.session.write(b"exit 7").unwrap();
    assert_eq!(read_until(&rx, "").1, Some(Some(7)));
}

#[test]
fn refused_password_asks_again_and_offers_to_save() {
    let f = fixture::start(4);
    let secret = "hunter2-do-not-print";
    let mut t = Try::new(&f, &[Login::Password]);
    t.password = Some(secret);
    t.answers = vec![Some((vec![PASSWORD], true))];
    let o = run(&f, t);
    assert_eq!(o.prompts.len(), 1);
    assert_eq!(
        o.prompts[0].error.as_deref(),
        Some("The saved password was refused.")
    );
    assert!(o.prompts[0].offer_save && !o.prompts[0].fields[0].echo);
    let (c, _) = connected(o);
    assert!(matches!(&c.saves[..], [(0, Save::Password(p))] if p.as_str() == PASSWORD));
}

#[test]
fn cancelling_a_prompt_stops_without_leaking_the_password() {
    let f = fixture::start(5);
    let secret = "hunter2-do-not-print";
    let mut t = Try::new(&f, &[Login::Password]);
    t.password = Some(secret);
    t.answers = vec![None];
    let o = run(&f, t);
    let err = o.result.err().expect("cancelled");
    assert_eq!(err, Failure::Cancelled);
    let shown = format!(
        "{err} {err:?} {} {:?}",
        serde_json::to_string(&err).unwrap(),
        o.prompts
    );
    assert!(!shown.contains(secret), "password leaked: {shown}");
}

#[test]
fn every_key_type_logs_in() {
    for (i, text) in [ED25519, ECDSA, RSA].into_iter().enumerate() {
        let f = fixture::start(10 + i as u8);
        let mut t = Try::new(&f, &[Login::Key]);
        t.key = Some((text, None));
        let o = run(&f, t);
        assert!(o.prompts.is_empty());
        let (c, _) = connected(o);
        assert_eq!(c.method, Login::Key);
        assert_eq!(*f.seen.accepted.lock().unwrap(), ["publickey"], "key #{i}");
    }
}

#[test]
fn encrypted_key_asks_until_the_passphrase_is_right() {
    let f = fixture::start(13);
    let mut t = Try::new(&f, &[Login::Key]);
    t.key = Some((ENCRYPTED, None));
    t.answers = vec![
        Some((vec!["wrong"], false)),
        Some((vec!["correct horse"], true)),
    ];
    let o = run(&f, t);
    assert_eq!(o.prompts.len(), 2);
    assert_eq!(o.prompts[0].error, None);
    assert_eq!(o.prompts[1].error.as_deref(), Some("Wrong passphrase."));
    assert_eq!(
        f.seen.auths(),
        1,
        "a wrong passphrase is caught locally, not sent"
    );
    let (c, _) = connected(o);
    assert!(
        matches!(&c.saves[..], [(0, Save::Passphrase { key_id, value })] if key_id == "k1" && value.as_str() == "correct horse")
    );
}

#[test]
fn saved_passphrase_needs_no_prompt() {
    let f = fixture::start(14);
    let mut t = Try::new(&f, &[Login::Key]);
    t.key = Some((ENCRYPTED, Some("correct horse")));
    let o = run(&f, t);
    assert!(o.prompts.is_empty());
    assert!(connected(o).0.saves.is_empty());
}

#[test]
fn wrong_passphrases_move_on_to_the_next_method() {
    let f = fixture::start(15);
    let mut t = Try::new(&f, &[Login::Key, Login::Password]);
    t.key = Some((ENCRYPTED, None));
    t.password = Some(PASSWORD);
    t.answers = vec![
        Some((vec!["a"], false)),
        Some((vec!["b"], false)),
        Some((vec!["c"], false)),
    ];
    let (c, _) = connected(run(&f, t));
    assert_eq!(c.method, Login::Password);
}

#[test]
fn methods_are_tried_in_order_and_the_winner_is_reported() {
    let f = fixture::start(16);
    let mut t = Try::new(&f, &[Login::Agent, Login::Key, Login::Password]);
    t.agent = Some(std::env::temp_dir().join("terminax-no-such-agent.sock"));
    t.password = Some(PASSWORD);
    let (c, _) = connected(run(&f, t));
    assert_eq!(c.method, Login::Password);
}

#[test]
fn all_methods_failing_says_why_for_each() {
    let f = fixture::start(17);
    let mut t = Try::new(&f, &[Login::Agent, Login::Key]);
    t.agent = Some(std::env::temp_dir().join("terminax-no-such-agent.sock"));
    match run(&f, t).result.err() {
        Some(Failure::AuthFailed { detail }) => {
            assert!(
                detail.contains("SSH agent: no agent is running"),
                "{detail}"
            );
            assert!(detail.contains("private key: no key chosen"), "{detail}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn keyboard_interactive_two_prompts() {
    let f = fixture::start(18);
    let mut t = Try::new(&f, &[Login::KeyboardInteractive]);
    t.answers = vec![Some((vec![PASSWORD], false)), Some((vec![CODE], false))];
    let o = run(&f, t);
    let fields: Vec<_> = o
        .prompts
        .iter()
        .map(|p| (p.fields[0].label.as_str(), p.fields[0].echo))
        .collect();
    assert_eq!(
        fields,
        [("Password: ", false), ("Verification code: ", true)]
    );
    assert!(
        o.prompts
            .iter()
            .all(|p| !p.offer_save && p.title == "Two-step login")
    );
    let (c, _) = connected(o);
    assert_eq!(c.method, Login::KeyboardInteractive);
}

#[test]
fn keyboard_interactive_wrong_code_is_refused() {
    let f = fixture::start(19);
    let mut t = Try::new(&f, &[Login::KeyboardInteractive]);
    t.answers = vec![Some((vec![PASSWORD], false)), Some((vec!["000000"], false))];
    assert!(matches!(
        run(&f, t).result.err(),
        Some(Failure::AuthFailed { .. })
    ));
}

#[cfg(unix)]
#[test]
fn agent_login() {
    use futures::StreamExt;
    use russh::keys::agent::client::AgentClient;
    use russh::keys::agent::server::{Agent, serve};

    #[derive(Clone)]
    struct TestAgent;
    impl Agent for TestAgent {}

    let dir = std::env::temp_dir().join(format!("terminax-agent-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let sock = dir.join("agent.sock");
    let listener = RUNTIME
        .block_on(async { tokio::net::UnixListener::bind(&sock) })
        .unwrap();
    let incoming = futures::stream::unfold(listener, |l| async move {
        Some((l.accept().await.map(|(s, _)| s), l))
    })
    .boxed();
    RUNTIME.spawn(serve(incoming, TestAgent));
    RUNTIME.block_on(async {
        let mut a = AgentClient::connect_uds(&sock).await.unwrap();
        let key = russh::keys::PrivateKey::from_openssh(ED25519.trim()).unwrap();
        a.add_identity(&key, &[]).await.unwrap();
    });

    let f = fixture::start(20);
    let mut t = Try::new(&f, &[Login::Agent]);
    t.agent = Some(sock);
    let o = run(&f, t);
    assert!(o.prompts.is_empty());
    let (c, _) = connected(o);
    assert_eq!(c.method, Login::Agent);
    assert_eq!(*f.seen.accepted.lock().unwrap(), ["publickey"]);
}

#[test]
fn unknown_host_is_reported_before_any_credential() {
    let f = fixture::start(21);
    let mut t = Try::new(&f, &[Login::Password]);
    t.known = None;
    t.password = Some(PASSWORD);
    let o = run(&f, t);
    assert!(
        o.prompts.is_empty(),
        "nothing is asked of an unverified host"
    );
    match o.result.err().expect("not trusted") {
        Failure::UnknownHost {
            host,
            port,
            key_type,
            fingerprint: fp,
            key,
        } => {
            assert_eq!((host.as_str(), port), ("127.0.0.1", f.addr.port()));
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
    let f = fixture::start(22);
    let impostor = fixture::start(23);
    let mut t = Try::new(&f, &[Login::Password]);
    t.known = Some(KnownHost {
        port: f.addr.port(),
        ..known(&impostor)
    });
    t.password = Some(PASSWORD);
    match run(&f, t).result.err().expect("blocked") {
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
fn closed_port_is_unreachable() {
    let f = fixture::start(24);
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut t = Try::new(&f, &[Login::Password]);
    t.known = None;
    let fake = Fixture {
        addr: ([127, 0, 0, 1], port).into(),
        key: f.key.clone(),
        seen: f.seen.clone(),
        root: None,
    };
    assert!(matches!(
        run(&fake, t).result.err(),
        Some(Failure::Unreachable { .. })
    ));
}

#[test]
fn close_hangs_up_and_ends_the_reader() {
    let f = fixture::start(25);
    let mut t = Try::new(&f, &[Login::Password]);
    t.password = Some(PASSWORD);
    let (mut c, rx) = connected(run(&f, t));
    read_until(&rx, "ready");
    c.session.close();
    assert!(c.session.write(b"late").is_err());
    assert!(
        read_until(&rx, "").1.is_some(),
        "the connection must end after close"
    );
}

#[test]
fn two_jump_hosts_carry_the_session() {
    let (outer, middle, dest) = (fixture::start(30), fixture::start(31), fixture::start(32));
    let mut t = Try::new(&dest, &[Login::Password]);
    t.jumps = vec![jump(&outer), jump(&middle)];
    t.answers = vec![Some((vec![PASSWORD], true))];
    let o = run(&dest, t);
    assert_eq!(o.prompts.len(), 1, "only the destination asks");
    assert_eq!(o.prompts[0].hop, format!("{USER}@127.0.0.1"));
    let (mut c, rx) = connected(o);
    assert!(
        matches!(&c.saves[..], [(2, Save::Password(_))]),
        "a save names its hop"
    );
    read_until(&rx, "ready");
    c.session.write(b"through").unwrap();
    assert!(read_until(&rx, "through").0.contains("through"));
    // Each Jump Host forwarded exactly the next hop, and every hop logged in on its own.
    assert_eq!(
        *outer.seen.forwards.lock().unwrap(),
        [format!("127.0.0.1:{}", middle.addr.port())]
    );
    assert_eq!(
        *middle.seen.forwards.lock().unwrap(),
        [format!("127.0.0.1:{}", dest.addr.port())]
    );
    for f in [&outer, &middle, &dest] {
        assert_eq!(*f.seen.accepted.lock().unwrap(), ["password"]);
    }
    c.session.close();
    assert!(
        read_until(&rx, "").1.is_some(),
        "closing ends the whole chain"
    );
}

#[test]
fn changed_key_on_the_middle_hop_blocks_the_chain() {
    let (outer, middle, dest, impostor) = (
        fixture::start(33),
        fixture::start(34),
        fixture::start(35),
        fixture::start(36),
    );
    let mut t = Try::new(&dest, &[Login::Password]);
    t.password = Some(PASSWORD);
    let mut mid = jump(&middle);
    mid.known = Some(KnownHost {
        port: middle.addr.port(),
        ..known(&impostor)
    });
    t.jumps = vec![jump(&outer), mid];
    match run(&dest, t).result.err().expect("blocked") {
        Failure::ChangedHost {
            host,
            port,
            fingerprint: fp,
            ..
        } => {
            assert_eq!(
                (host.as_str(), port),
                ("127.0.0.1", middle.addr.port()),
                "names the hop"
            );
            assert_eq!(fp, fingerprint(&middle.key));
        }
        other => panic!("expected ChangedHost, got {other:?}"),
    }
    assert_eq!(
        middle.seen.auths(),
        0,
        "no credential goes to the changed hop"
    );
    assert_eq!(dest.seen.auths(), 0);
    assert!(
        dest.seen.forwards.lock().unwrap().is_empty()
            && middle.seen.forwards.lock().unwrap().is_empty()
    );
}

#[test]
fn an_unknown_destination_behind_a_jump_host_is_reported_by_name() {
    let (outer, dest) = (fixture::start(37), fixture::start(38));
    let mut t = Try::new(&dest, &[Login::Password]);
    t.known = None;
    t.jumps = vec![jump(&outer)];
    match run(&dest, t).result.err() {
        Some(Failure::UnknownHost {
            port,
            fingerprint: fp,
            ..
        }) => {
            assert_eq!(port, dest.addr.port());
            assert_eq!(fp, fingerprint(&dest.key));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(dest.seen.auths(), 0);
}

#[test]
fn jump_host_failures_say_which_hop() {
    let (outer, dest) = (fixture::start(39), fixture::start(40));
    let mut t = Try::new(&dest, &[Login::Password]);
    t.password = Some(PASSWORD);
    let mut j = jump(&outer);
    j.password = Some(Zeroizing::new("wrong".into()));
    t.jumps = vec![j];
    t.answers = vec![None];
    // The Jump Host's own prompt is labelled with its hop, then cancelling stops everything.
    let o = run(&dest, t);
    assert_eq!(o.prompts[0].hop, format!("{USER}@127.0.0.1"));
    assert_eq!(o.result.err(), Some(Failure::Cancelled));

    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut t = Try::new(&dest, &[Login::Password]);
    t.jumps = vec![jump(&outer)];
    let gone = Fixture {
        addr: ([127, 0, 0, 1], port).into(),
        key: dest.key.clone(),
        seen: dest.seen.clone(),
        root: None,
    };
    match run(&gone, t).result.err() {
        Some(Failure::Unreachable { reason }) => {
            assert!(reason.contains("the Jump Host could not reach"), "{reason}")
        }
        other => panic!("{other:?}"),
    }
}

mod forwards {
    use super::*;
    use crate::profile::{Forward, ForwardKind};
    use crate::ssh::forward::{Forwards, State, Status};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn free_port() -> u16 {
        std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    }

    /// A TCP echo server; its port.
    fn echo_server() -> u16 {
        let l = RUNTIME
            .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
            .unwrap();
        let port = l.local_addr().unwrap().port();
        RUNTIME.spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                RUNTIME.spawn(async move {
                    let (mut r, mut w) = s.split();
                    let _ = tokio::io::copy(&mut r, &mut w).await;
                });
            }
        });
        port
    }

    type Log = Arc<Mutex<Vec<Status>>>;

    /// A logged-in Session, its forwards, and every status they report (as sent, and kept).
    fn session(f: &Fixture) -> (Connected, Forwards, Receiver<Status>, Log) {
        let mut t = Try::new(f, &[Login::Password]);
        t.password = Some(PASSWORD);
        let c = run(f, t).result.unwrap();
        let (tx, rx) = mpsc::channel();
        let log = Log::default();
        let kept = log.clone();
        let fw = Forwards::new(
            c.link.clone(),
            Arc::new(move |s: &Status| {
                kept.lock().unwrap().push(s.clone());
                drop(tx.send(s.clone()))
            }),
        );
        (c, fw, rx, log)
    }

    fn until(rx: &Receiver<Status>, id: u32, want: impl Fn(&State) -> bool) -> Status {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if let Ok(s) = rx.recv_timeout(Duration::from_millis(50))
                && s.id == id
                && want(&s.state)
            {
                return s;
            }
        }
        panic!("forward {id} never reached the state");
    }

    fn fwd(kind: ForwardKind, listen_port: u16, target_port: u16) -> Forward {
        Forward {
            kind,
            listen_port,
            all_interfaces: false,
            target_host: "127.0.0.1".into(),
            target_port,
        }
    }

    /// 4 MiB through `port` and back, after `socks` (if any) asked for the echo server.
    fn round_trip(port: u16, socks: Option<u16>) {
        RUNTIME.block_on(async {
            let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port))
                .await
                .unwrap();
            if let Some(echo) = socks {
                crate::net::connect_socks5(&mut s, None, "127.0.0.1", echo)
                    .await
                    .unwrap();
            }
            let data: Vec<u8> = (0..4 << 20).map(|i: u32| (i % 251) as u8).collect();
            let (mut r, mut w) = s.into_split();
            let sent = data.clone();
            let writer = tokio::spawn(async move { w.write_all(&sent).await.unwrap() });
            let mut got = vec![0u8; data.len()];
            tokio::time::timeout(Duration::from_secs(20), r.read_exact(&mut got))
                .await
                .expect("in time")
                .unwrap();
            writer.await.unwrap();
            assert!(got == data, "the bytes came back unchanged");
        });
    }

    #[test]
    fn each_kind_carries_data_both_ways() {
        let f = fixture::start(60);
        let echo = echo_server();
        let (_c, fw, rx, log) = session(&f);

        let (lp, dp, rp) = (free_port(), free_port(), free_port());
        let local = fw.add(fwd(ForwardKind::Local, lp, echo)).unwrap();
        until(&rx, local, |s| *s == State::Listening);
        round_trip(lp, None);

        let dynamic = fw.add(fwd(ForwardKind::Dynamic, dp, 0)).unwrap();
        until(&rx, dynamic, |s| *s == State::Listening);
        round_trip(dp, Some(echo));
        assert!(
            f.seen
                .forwards
                .lock()
                .unwrap()
                .contains(&format!("127.0.0.1:{echo}")),
            "the server, not this machine, made the connection"
        );

        let remote = fw.add(fwd(ForwardKind::Remote, rp, echo)).unwrap();
        until(&rx, remote, |s| *s == State::Listening);
        round_trip(rp, None);

        let seen = log.lock().unwrap().clone();
        assert!(fw.list().iter().all(|s| s.state == State::Listening));
        for id in [local, dynamic, remote] {
            assert!(
                seen.iter().any(|s| s.id == id && s.connections == 1),
                "forward {id}'s connection is counted"
            );
        }
    }

    #[test]
    fn failures_stay_with_the_forward() {
        let f = fixture::start(61);
        let (c, fw, rx, _) = session(&f);
        let held = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let busy = held.local_addr().unwrap().port();
        let id = fw.add(fwd(ForwardKind::Local, busy, 9)).unwrap();
        match until(&rx, id, |s| matches!(s, State::Failed { .. })).state {
            State::Failed { reason } => assert!(reason.contains("already in use"), "{reason}"),
            _ => unreachable!(),
        }
        let id = fw
            .add(fwd(ForwardKind::Remote, fixture::REFUSED_PORT as u16, 9))
            .unwrap();
        match until(&rx, id, |s| matches!(s, State::Failed { .. })).state {
            State::Failed { reason } => assert!(reason.contains("refused to listen"), "{reason}"),
            _ => unreachable!(),
        }
        // The Session is untouched.
        let mut session = c.session;
        session.write(b"still here\n").unwrap();
    }

    #[test]
    fn a_forwarded_channel_nobody_asked_for_is_refused() {
        let f = fixture::start(62);
        let (_c, _fw, _rx, _) = session(&f);
        let h = f.seen.handle.lock().unwrap().clone().unwrap();
        let r = RUNTIME.block_on(h.channel_open_forwarded_tcpip("127.0.0.1", 4242, "1.2.3.4", 5));
        assert!(r.is_err(), "refused, never connected anywhere");
    }

    #[test]
    fn closing_the_session_closes_its_listeners() {
        let f = fixture::start(63);
        let (c, fw, rx, _) = session(&f);
        let (lp, dp) = (free_port(), free_port());
        let a = fw.add(fwd(ForwardKind::Local, lp, 9)).unwrap();
        fw.add(fwd(ForwardKind::Dynamic, dp, 0)).unwrap();
        // Both at once: `until` drops other forwards' statuses, and b may report first.
        let end = Instant::now() + Duration::from_secs(5);
        while !fw.list().iter().all(|s| s.state == State::Listening) {
            assert!(Instant::now() < end, "both forwards listen");
            std::thread::sleep(Duration::from_millis(20));
        }
        drop(rx);
        fw.stop(a);
        assert_eq!(fw.list()[0].state, State::Stopped);
        // Aborted tasks drop their listeners on the runtime's next turn.
        let free = |p| {
            let end = Instant::now() + Duration::from_secs(5);
            while Instant::now() < end {
                if std::net::TcpListener::bind(("127.0.0.1", p)).is_ok() {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            false
        };
        assert!(free(lp), "a stopped forward's port can be bound again");
        drop(fw);
        drop(c);
        assert!(free(dp), "a closed Session's ports can be bound again");
    }
}

/// A stand-in local X server on 127.0.0.1:60nn: records each connection's setup, answers "OK".
fn fake_x_server() -> (u32, Arc<Mutex<Vec<Vec<u8>>>>) {
    let got = Arc::new(Mutex::new(Vec::new()));
    for n in 40..100u32 {
        let Ok(l) = std::net::TcpListener::bind(("127.0.0.1", (6000 + n) as u16)) else {
            continue;
        };
        let g = got.clone();
        std::thread::spawn(move || {
            use std::io::{Read, Write};
            for mut c in l.incoming().flatten() {
                let mut head = [0u8; 12 + 20 + 16];
                if c.read_exact(&mut head).is_ok() {
                    g.lock().unwrap().push(head.to_vec());
                    let _ = c.write_all(b"OK");
                }
            }
        });
        return (n, got);
    }
    panic!("no free X display port");
}

fn x11_setup(cookie: &[u8]) -> Vec<u8> {
    let mut v = vec![b'l', 0, 11, 0, 0, 0, 18, 0, 16, 0, 0, 0];
    v.extend_from_slice(b"MIT-MAGIC-COOKIE-1\0\0");
    v.extend_from_slice(cookie);
    v
}

fn from_hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn x11_channels_carry_the_real_cookie_and_a_wrong_one_is_refused() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (n, got) = fake_x_server();
    // A cookie file with the display's real cookie, as xauth writes it for a TCP display.
    let dir = std::env::temp_dir().join(format!("terminax-x11-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("Xauthority");
    let mut auth = 0u16.to_be_bytes().to_vec();
    for f in [
        &[127u8, 0, 0, 1][..],
        n.to_string().as_bytes(),
        crate::x11::MIT.as_bytes(),
        &[0xAB; 16],
    ] {
        auth.extend_from_slice(&(f.len() as u16).to_be_bytes());
        auth.extend_from_slice(f);
    }
    std::fs::write(&file, auth).unwrap();
    let counts = Arc::new(Mutex::new(Vec::new()));
    let c2 = counts.clone();
    let x = crate::x11::X11::prepare(
        Some(&format!("127.0.0.1:{n}.0")),
        true,
        Some(file),
        move |k| c2.lock().unwrap().push(k),
    )
    .unwrap();

    let f = fixture::start(40);
    let mut t = Try::new(&f, &[Login::Password]);
    t.password = Some(PASSWORD);
    t.x11 = Some(x);
    let (_c, rx) = connected(run(&f, t));
    assert!(
        read_until(&rx, "ready")
            .0
            .contains("X11 forwarding to 127.0.0.1:")
    );
    let (proto, fake, screen) = f.seen.x11.lock().unwrap().clone().unwrap();
    assert_eq!((proto.as_str(), screen), (crate::x11::MIT, 0));
    assert_ne!(
        from_hex(&fake),
        vec![0xAB; 16],
        "the server never sees the real cookie"
    );

    let h = f.seen.handle.lock().unwrap().clone().unwrap();
    RUNTIME.block_on(async {
        let mut ch = h
            .channel_open_x11("127.0.0.1", 5555)
            .await
            .unwrap()
            .into_stream();
        ch.write_all(&x11_setup(&from_hex(&fake))).await.unwrap();
        let mut ok = [0u8; 2];
        tokio::time::timeout(Duration::from_secs(5), ch.read_exact(&mut ok))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&ok, b"OK");

        let mut bad = h
            .channel_open_x11("127.0.0.1", 5556)
            .await
            .unwrap()
            .into_stream();
        bad.write_all(&x11_setup(&[0xCD; 16])).await.unwrap();
        let mut b = [0u8; 1];
        let r = tokio::time::timeout(Duration::from_secs(5), bad.read(&mut b))
            .await
            .unwrap();
        assert!(
            matches!(r, Ok(0) | Err(_)),
            "a wrong cookie gets the channel closed"
        );
    });
    let seen = got.lock().unwrap().clone();
    assert_eq!(
        seen,
        vec![x11_setup(&[0xAB; 16])],
        "only the right cookie reached the X server, swapped"
    );
    assert_eq!(
        counts.lock().unwrap()[..2],
        [0, 1],
        "agreed, then one window's connection"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_x11_channel_nobody_asked_for_is_refused() {
    let f = fixture::start(41);
    let mut t = Try::new(&f, &[Login::Password]);
    t.password = Some(PASSWORD);
    let (_c, rx) = connected(run(&f, t));
    read_until(&rx, "ready");
    let h = f.seen.handle.lock().unwrap().clone().unwrap();
    assert!(
        RUNTIME
            .block_on(h.channel_open_x11("127.0.0.1", 5555))
            .is_err()
    );
}

#[test]
fn a_jump_chain_dials_through_its_jump_hosts_once_per_connection() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (outer, middle) = (fixture::start(90), fixture::start(91));
    let echo = RUNTIME
        .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
        .unwrap();
    let port = echo.local_addr().unwrap().port();
    RUNTIME.spawn(async move {
        loop {
            let (mut s, _) = echo.accept().await.unwrap();
            tokio::spawn(async move {
                let (mut r, mut w) = s.split();
                let _ = tokio::io::copy(&mut r, &mut w).await;
            });
        }
    });
    let prompter: Prompter = Arc::new(|_| Box::pin(async { None }));
    let (t, saves) = RUNTIME
        .block_on(jump_chain(
            crate::net::Via::Direct,
            vec![jump(&outer), jump(&middle)],
            prompter,
            |_| {},
        ))
        .unwrap();
    assert!(saves.is_empty(), "the saved passwords were used");
    let via = crate::net::Via::Ssh(t);
    assert_eq!(via.label().as_deref(), Some("through a Jump Host"));
    for word in [b"one", b"two"] {
        RUNTIME.block_on(async {
            let mut s = crate::net::dial(&via, "127.0.0.1", port).await.unwrap();
            s.write_all(word).await.unwrap();
            let mut got = [0u8; 3];
            s.read_exact(&mut got).await.unwrap();
            assert_eq!(&got, word);
        });
    }
    assert_eq!(
        *middle.seen.forwards.lock().unwrap(),
        [format!("127.0.0.1:{port}"), format!("127.0.0.1:{port}")],
        "the last Jump Host opens one channel per dial"
    );
    assert_eq!(
        outer.seen.forwards.lock().unwrap().len(),
        1,
        "the chain is made once"
    );
}

#[test]
fn a_jump_chain_names_the_jump_host_that_failed() {
    let outer = fixture::start(92);
    let mut hop = jump(&outer);
    // A port nothing listens on: the hop cannot be reached.
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    hop.target.port = closed.local_addr().unwrap().port();
    drop(closed);
    let prompter: Prompter = Arc::new(|_| Box::pin(async { None }));
    let r = RUNTIME.block_on(jump_chain(
        crate::net::Via::Direct,
        vec![hop],
        prompter,
        |_| {},
    ));
    match r.err() {
        Some(Failure::Unreachable { reason }) => {
            assert!(
                reason.starts_with(&format!("Jump Host {USER}@127.0.0.1")),
                "{reason}"
            );
        }
        f => panic!("{f:?}"),
    }
}
