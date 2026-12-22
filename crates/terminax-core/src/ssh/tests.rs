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
        hops: t.jumps.into_iter().chain([dest]).collect(),
        agent_socket: t.agent,
        prompter,
        size: Size {
            cols: 100,
            rows: 30,
        },
        flow: Arc::new(Flow::default()),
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
        let prompter: Prompter = Arc::new(|_| Box::pin(async { None }));
        let opts = Options {
            hops: vec![Hop {
                target: Target {
                    host: host.into(),
                    port,
                    user: user.into(),
                },
                known,
                methods: vec![Login::Password],
                password: Some(Zeroizing::new(pw.into())),
                key: None,
            }],
            agent_socket: None,
            prompter,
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
    let (c, rx) = go(Some(KnownHost {
        host: host.into(),
        port,
        key,
    }));
    let mut s = c.expect("logs in").session;
    s.write(b"echo T=$TERM C=$COLUMNS; exit 3\n").unwrap();
    let (out, exit) = read_until(&rx, "");
    assert!(out.contains("T=xterm-256color C=90"), "{out}");
    assert_eq!(exit, Some(Some(3)));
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
    };
    match run(&gone, t).result.err() {
        Some(Failure::Unreachable { reason }) => {
            assert!(reason.contains("the Jump Host could not reach"), "{reason}")
        }
        other => panic!("{other:?}"),
    }
}
