//! SSH interop: `terminax-core` against real OpenSSH servers in containers. Run with
//! `scripts/conformance/ssh-interop.sh`, which starts them and sets `TERMINAX_INTEROP=1`;
//! without it every test here returns at once.

use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[cfg(unix)]
use russh::keys::PrivateKey;
#[cfg(unix)]
use russh::keys::agent::client::AgentClient;
use terminax_core::edit::{EditDir, Stamp, Watch};
use terminax_core::flow::Flow;
use terminax_core::profile::Login;
use terminax_core::session::{Event, Size, TerminalSession};
use terminax_core::sftp::{self, Entry, FileSession, FsError, Reason, SftpSession};
use terminax_core::ssh::{
    self, Answer, Connected, Failure, Hop, KeyMaterial, KnownHost, Options, Prompt, Prompter,
    Target,
};
use terminax_core::stats;
use terminax_core::transfer::{Direction, Queue, Request, Resolve, State as TransferState};
use zeroize::Zeroizing;

/// The servers from `scripts/conformance/ssh/compose.yaml`.
const TARGET: u16 = 2231;
const JUMP: u16 = 2232;
const PASSWORD: &str = "interop-pw";

const ED25519: &str = include_str!("../src/ssh/testkeys/ed25519");
const ECDSA: &str = include_str!("../src/ssh/testkeys/ecdsa");
const RSA: &str = include_str!("../src/ssh/testkeys/rsa");
const ENCRYPTED: &str = include_str!("../src/ssh/testkeys/encrypted");

fn enabled() -> bool {
    let on = std::env::var_os("TERMINAX_INTEROP").is_some();
    if !on {
        eprintln!("skipped: run scripts/conformance/ssh-interop.sh");
    }
    on
}

fn hop(host: &str, port: u16, user: &str, methods: &[Login]) -> Hop {
    Hop {
        target: Target {
            host: host.into(),
            port,
            user: user.into(),
        },
        known: None,
        methods: methods.to_vec(),
        password: None,
        key: None,
    }
}

fn key(text: &str) -> KeyMaterial {
    KeyMaterial {
        id: "k".into(),
        name: "test".into(),
        text: Zeroizing::new(text.into()),
        passphrase: None,
    }
}

/// Answers each prompt with `answer(prompt)`; `None` cancels. Records every prompt.
fn prompter(
    answer: impl Fn(&Prompt) -> Option<Vec<String>> + Send + Sync + 'static,
) -> (Prompter, Arc<Mutex<Vec<Prompt>>>) {
    let log = Arc::new(Mutex::new(Vec::new()));
    let seen = log.clone();
    let p: Prompter = Arc::new(move |p| {
        let a = answer(&p).map(|v| Answer {
            values: v.into_iter().map(Zeroizing::new).collect(),
            save: false,
        });
        seen.lock().unwrap().push(p);
        Box::pin(async move { a })
    });
    (p, log)
}

fn no_prompts() -> Prompter {
    prompter(|p| panic!("unexpected prompt: {p:?}")).0
}

fn connect(
    hops: Vec<Hop>,
    agent: Option<std::path::PathBuf>,
    prompter: Prompter,
) -> (Result<Connected, Failure>, Receiver<Event>) {
    connect_via(Default::default(), hops, agent, prompter)
}

/// The SOCKS5 proxy of scripts/conformance/socks: port 1080 open, 1081 with a login.
fn socks(login: Option<&str>) -> terminax_core::net::Via {
    terminax_core::net::Via::Socks5 {
        host: "127.0.0.1".into(),
        port: if login.is_some() { 1081 } else { 1080 },
        login: login.map(|pw| ("proxyuser".into(), Zeroizing::new(pw.into()))),
    }
}

fn connect_via(
    route: terminax_core::net::Via,
    hops: Vec<Hop>,
    agent: Option<std::path::PathBuf>,
    prompter: Prompter,
) -> (Result<Connected, Failure>, Receiver<Event>) {
    connect_x11(route, hops, agent, prompter, None)
}

fn connect_x11(
    route: terminax_core::net::Via,
    hops: Vec<Hop>,
    agent: Option<std::path::PathBuf>,
    prompter: Prompter,
    x11: Option<Arc<terminax_core::x11::X11>>,
) -> (Result<Connected, Failure>, Receiver<Event>) {
    let (tx, rx) = mpsc::channel();
    let opts = Options {
        route,
        hops,
        agent_socket: agent,
        prompter,
        size: Size {
            cols: 120,
            rows: 40,
        },
        flow: Arc::new(Flow::default()),
        x11: x11.map(Ok),
    };
    let r = ssh::runtime().block_on(ssh::connect(opts, |_| {}, move |e| drop(tx.send(e))));
    (r, rx)
}

/// The key a server presents, learned the way the app does: from the first-contact failure.
fn learn(mut hops: Vec<Hop>) -> KnownHost {
    let last = hops.last_mut().unwrap();
    last.known = None;
    let (host, port) = (last.target.host.clone(), last.target.port);
    match connect(hops, None, no_prompts()).0.err() {
        Some(Failure::UnknownHost {
            key,
            host: h,
            port: p,
            ..
        }) if (h.as_str(), p) == (host.as_str(), port) => KnownHost { host, port, key },
        other => panic!("expected UnknownHost for {host}:{port}, got {other:?}"),
    }
}

fn trusted(mut h: Hop) -> Hop {
    h.known = Some(learn(vec![hop(
        &h.target.host,
        h.target.port,
        &h.target.user,
        &[],
    )]));
    h
}

fn alice(methods: &[Login]) -> Hop {
    trusted(hop("127.0.0.1", TARGET, "alice", methods))
}

fn up(r: (Result<Connected, Failure>, Receiver<Event>)) -> (Connected, Receiver<Event>) {
    match r.0 {
        Ok(c) => (c, r.1),
        Err(f) => panic!("expected a Session, got {f:?}"),
    }
}

/// Output until `want` appears (acking as a UI would), or what came within `limit`.
fn read_until(
    c: &Connected,
    rx: &Receiver<Event>,
    want: &str,
    limit: Duration,
) -> (String, Option<Option<u32>>) {
    let mut out = String::new();
    let end = Instant::now() + limit;
    while Instant::now() < end {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(Event::Data(d)) => {
                c.session.ack(d.len());
                out.push_str(&String::from_utf8_lossy(&d));
                if !want.is_empty() && out.contains(want) {
                    break;
                }
            }
            Ok(Event::Exit(code)) => return (out, Some(code)),
            Err(_) => {}
        }
    }
    (out, None)
}

fn shell_works(mut c: Connected, rx: Receiver<Event>) {
    c.session
        .write(b"echo T=$TERM C=$COLUMNS U=$(whoami); exit 3\n")
        .unwrap();
    let (out, exit) = read_until(&c, &rx, "", Duration::from_secs(10));
    assert!(out.contains("T=xterm-256color C=120 U=alice"), "{out}");
    assert_eq!(exit, Some(Some(3)));
}

#[test]
fn password() {
    if !enabled() {
        return;
    }
    let mut h = alice(&[Login::Password]);
    h.password = Some(Zeroizing::new(PASSWORD.into()));
    let (c, rx) = up(connect(vec![h], None, no_prompts()));
    assert_eq!(c.method, Login::Password);
    shell_works(c, rx);
}

#[test]
fn each_key_type() {
    if !enabled() {
        return;
    }
    for (name, text) in [("ed25519", ED25519), ("ecdsa", ECDSA), ("rsa", RSA)] {
        let mut h = alice(&[Login::Key]);
        h.key = Some(key(text));
        let (c, rx) = connect(vec![h], None, no_prompts());
        let (c, rx) = up((c.map_err(|f| panic!("{name}: {f:?}")), rx));
        assert_eq!(c.method, Login::Key, "{name}");
        shell_works(c, rx);
    }
}

#[test]
fn encrypted_key_with_wrong_then_right_passphrase() {
    if !enabled() {
        return;
    }
    let tries = Arc::new(Mutex::new(vec!["wrong", "correct horse"].into_iter()));
    let (ask, asked) = prompter(move |_| tries.lock().unwrap().next().map(|s| vec![s.to_owned()]));
    let mut h = alice(&[Login::Key]);
    h.key = Some(key(ENCRYPTED));
    let (c, rx) = up(connect(vec![h], None, ask));
    assert_eq!(asked.lock().unwrap().len(), 2);
    shell_works(c, rx);
}

#[cfg(unix)]
#[test]
fn agent() {
    if !enabled() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("terminax-interop-agent-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let sock = dir.join("agent.sock");
    // A real OpenSSH agent, in the foreground so it ends with this test.
    let mut agent = std::process::Command::new("ssh-agent")
        .arg("-D")
        .arg("-a")
        .arg(&sock)
        .stdout(std::process::Stdio::null())
        .spawn()
        .expect("ssh-agent is installed");
    let end = Instant::now() + Duration::from_secs(5);
    while !sock.exists() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    ssh::runtime().block_on(async {
        let mut a = AgentClient::connect_uds(&sock).await.unwrap();
        a.add_identity(&PrivateKey::from_openssh(RSA.trim()).unwrap(), &[])
            .await
            .unwrap();
    });
    let result = connect(vec![alice(&[Login::Agent])], Some(sock), no_prompts());
    let _ = agent.kill();
    let _ = agent.wait();
    let (c, rx) = up(result);
    assert_eq!(c.method, Login::Agent);
    shell_works(c, rx);
}

/// RFC 6238 code for the secret in `scripts/conformance/ssh/google_authenticator`.
fn totp() -> String {
    let step = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
        / 30;
    let k = ring::hmac::Key::new(
        ring::hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY,
        b"Hello!\xde\xad\xbe\xef",
    );
    let h = ring::hmac::sign(&k, &step.to_be_bytes());
    let h = h.as_ref();
    let o = usize::from(h[19] & 0xf);
    let n = u32::from_be_bytes([h[o] & 0x7f, h[o + 1], h[o + 2], h[o + 3]]);
    format!("{:06}", n % 1_000_000)
}

#[test]
fn keyboard_interactive_password_then_code() {
    if !enabled() {
        return;
    }
    let (ask, asked) = prompter(|p| {
        let label = p
            .fields
            .first()
            .map(|f| f.label.to_lowercase())
            .unwrap_or_default();
        Some(vec![if label.contains("verification") {
            totp()
        } else {
            PASSWORD.to_owned()
        }])
    });
    let h = trusted(hop(
        "127.0.0.1",
        TARGET,
        "bob",
        &[Login::KeyboardInteractive],
    ));
    let (mut c, rx) = up(connect(vec![h], None, ask));
    assert_eq!(c.method, Login::KeyboardInteractive);
    let labels: Vec<_> = asked
        .lock()
        .unwrap()
        .iter()
        .flat_map(|p| p.fields.iter().map(|f| (f.label.clone(), f.echo)))
        .collect();
    assert_eq!(labels.len(), 2, "{labels:?}");
    assert!(
        labels[0].0.contains("Password") && !labels[0].1,
        "{labels:?}"
    );
    assert!(labels[1].0.contains("Verification code"), "{labels:?}");
    c.session.write(b"whoami; exit\n").unwrap();
    assert!(
        read_until(&c, &rx, "", Duration::from_secs(10))
            .0
            .contains("bob")
    );
}

#[test]
fn jump_host() {
    if !enabled() {
        return;
    }
    let mut jump = trusted(hop("127.0.0.1", JUMP, "alice", &[Login::Key]));
    jump.key = Some(key(ED25519));
    // The Jump Host reaches the destination by its name on the private network.
    let mut dest = hop("target", 22, "alice", &[Login::Password]);
    dest.known = Some(learn(vec![
        Hop {
            key: Some(key(ED25519)),
            ..trusted(hop("127.0.0.1", JUMP, "alice", &[Login::Key]))
        },
        hop("target", 22, "alice", &[]),
    ]));
    dest.password = Some(Zeroizing::new(PASSWORD.into()));
    let (c, rx) = up(connect(vec![jump, dest], None, no_prompts()));
    shell_works(c, rx);
}

#[test]
fn changed_host_key_is_refused() {
    if !enabled() {
        return;
    }
    let real = learn(vec![hop("127.0.0.1", TARGET, "alice", &[])]);
    let other = learn(vec![hop("127.0.0.1", JUMP, "alice", &[])]);
    assert_ne!(real.key, other.key, "each container has its own host key");
    let mut h = hop("127.0.0.1", TARGET, "alice", &[Login::Password]);
    h.known = Some(KnownHost {
        key: other.key,
        ..real
    });
    h.password = Some(Zeroizing::new(PASSWORD.into()));
    assert!(matches!(
        connect(vec![h], None, no_prompts()).0,
        Err(Failure::ChangedHost { .. })
    ));
}

#[test]
fn ctrl_c_stops_a_100_mb_cat() {
    if !enabled() {
        return;
    }
    let mut h = alice(&[Login::Key]);
    h.key = Some(key(ED25519));
    let (mut c, rx) = up(connect(vec![h], None, no_prompts()));
    c.session.write(b"cat /srv/big.txt\n").unwrap();
    // Wait for the flood to be well under way.
    let mut got = 0usize;
    let end = Instant::now() + Duration::from_secs(20);
    while got < 4_000_000 && Instant::now() < end {
        if let Ok(Event::Data(d)) = rx.recv_timeout(Duration::from_millis(50)) {
            c.session.ack(d.len());
            got += d.len();
        }
    }
    assert!(got >= 4_000_000, "only {got} bytes in 20 s");
    let sent = Instant::now();
    c.session.write(b"\x03").unwrap();
    c.session.write(b"echo done-$((40+2))\n").unwrap();
    let (out, _) = read_until(&c, &rx, "done-42", Duration::from_secs(10));
    let took = sent.elapsed();
    got += out.len();
    assert!(
        out.contains("done-42"),
        "the shell did not come back after Ctrl+C"
    );
    assert!(got < 90_000_000, "Ctrl+C did not stop cat: {got} bytes");
    eprintln!("Ctrl+C to prompt: {took:?}, {got} bytes in all");
    assert!(took < Duration::from_secs(5), "took {took:?}");
}

// SFTP (M3-01): on the same connection as the shell, against OpenSSH's internal-sftp.

fn sftp_on(c: &Connected) -> SftpSession {
    ssh::runtime()
        .block_on(sftp::open(&c.link))
        .unwrap_or_else(|e| panic!("sftp: {e}"))
}

fn alice_sftp() -> (Connected, Receiver<Event>, SftpSession) {
    let mut h = alice(&[Login::Password]);
    h.password = Some(Zeroizing::new(PASSWORD.into()));
    let (c, rx) = up(connect(vec![h], None, no_prompts()));
    let s = sftp_on(&c);
    (c, rx, s)
}

fn block<T>(f: impl std::future::Future<Output = T>) -> T {
    ssh::runtime().block_on(f)
}

fn list(s: &SftpSession, dir: &[u8]) -> Result<Vec<Entry>, FsError> {
    let mut all = Vec::new();
    block(s.list(dir, &mut |b| all.extend(b)))?;
    Ok(all)
}

/// A fresh folder in alice's home.
fn scratch(s: &SftpSession, name: &str) -> Vec<u8> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = format!("/home/alice/{name}-{nanos}").into_bytes();
    block(s.mkdir(&dir)).unwrap();
    dir
}

#[test]
fn sftp_file_operations() {
    if !enabled() {
        return;
    }
    let (c, rx, s) = alice_sftp();
    assert_eq!(block(s.realpath(b".")).unwrap(), b"/home/alice");
    assert!(
        s.chunk() > 32 * 1024,
        "OpenSSH announces its limits: {}",
        s.chunk()
    );
    let dir = scratch(&s, "ops");
    assert_eq!(block(s.mkdir(&dir)).unwrap_err().reason, Reason::Exists);

    let names: [&[u8]; 3] = [b"\xff\xfe-not-utf8", b"new\nline", b"-rf"];
    for n in names {
        let p = sftp::join(&dir, n);
        let f = block(s.open_write(&p, true)).unwrap();
        block(s.write(&f, 0, n.to_vec())).unwrap();
        block(s.close(f)).unwrap();
    }
    let mut listed: Vec<Vec<u8>> = list(&s, &dir)
        .unwrap()
        .into_iter()
        .map(|e| e.name)
        .collect();
    listed.sort();
    let mut want: Vec<Vec<u8>> = names.iter().map(|n| n.to_vec()).collect();
    want.sort();
    assert_eq!(listed, want);

    let a = sftp::join(&dir, b"-rf");
    let b = sftp::join(&dir, b"renamed");
    block(s.rename(&a, &b, false)).unwrap();
    let other = sftp::join(&dir, b"new\nline");
    assert_eq!(
        block(s.rename(&other, &b, false)).unwrap_err().reason,
        Reason::Exists
    );
    block(s.rename(&other, &b, true)).unwrap();
    let f = block(s.open_read(&b)).unwrap();
    assert_eq!(block(s.read(&f, 0, 100)).unwrap(), b"new\nline");
    block(s.close(f)).unwrap();

    block(s.chmod(&b, 0o600)).unwrap();
    assert_eq!(block(s.stat(&b, true)).unwrap().mode, Some(0o600));
    block(s.set_modified(&b, 1_600_000_000)).unwrap();
    assert_eq!(
        block(s.stat(&b, true)).unwrap().modified,
        Some(1_600_000_000)
    );

    let missing = block(s.stat(b"/home/alice/no-such-thing", true)).unwrap_err();
    assert_eq!(missing.reason, Reason::NotFound);
    let denied = list(&s, b"/root").unwrap_err();
    assert_eq!(denied.reason, Reason::PermissionDenied);
    assert_eq!(denied.to_string(), "Permission denied on /root");

    for e in list(&s, &dir).unwrap() {
        block(s.remove_file(&sftp::join(&dir, &e.name))).unwrap();
    }
    block(s.remove_dir(&dir)).unwrap();
    // The shell kept working alongside.
    shell_works(c, rx);
}

#[test]
fn sftp_lists_50k_entries_quickly() {
    if !enabled() {
        return;
    }
    let _alone = timed();
    let (_c, _rx, s) = alice_sftp();
    let start = Instant::now();
    let mut first = None;
    let mut n = 0;
    block(s.list(b"/srv/many", &mut |b| {
        first.get_or_insert(start.elapsed());
        n += b.len();
    }))
    .unwrap();
    let total = start.elapsed();
    eprintln!("50,000 entries: first batch {first:?}, all {total:?}");
    assert_eq!(n, 50_000);
    assert!(first.unwrap() < Duration::from_millis(200), "{first:?}");
    assert!(total < Duration::from_secs(2), "{total:?}");
}

#[test]
fn sftp_through_a_jump_host() {
    if !enabled() {
        return;
    }
    let mut jump = trusted(hop("127.0.0.1", JUMP, "alice", &[Login::Key]));
    jump.key = Some(key(ED25519));
    let mut dest = hop("target", 22, "alice", &[Login::Password]);
    dest.known = Some(learn(vec![
        Hop {
            key: Some(key(ED25519)),
            ..trusted(hop("127.0.0.1", JUMP, "alice", &[Login::Key]))
        },
        hop("target", 22, "alice", &[]),
    ]));
    dest.password = Some(Zeroizing::new(PASSWORD.into()));
    let (c, _rx) = up(connect(vec![jump, dest], None, no_prompts()));
    let s = sftp_on(&c);
    assert_eq!(block(s.realpath(b".")).unwrap(), b"/home/alice");
    assert!(
        list(&s, b"/srv")
            .unwrap()
            .iter()
            .any(|e| e.name == b"big.txt")
    );
}

// Transfers (M3-04, M3-06): big files each way, cut mid-way and resumed, checked by SHA-256.
// `TERMINAX_TRANSFER_MB` (default 1024) and `TERMINAX_CUTS` (default 1) size the run;
// `scripts/conformance/transfer-10g.sh` sets them for the 10 GB exit check.

/// Timed tests and the big transfer take turns, so one does not slow the other's clock.
fn timed() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn env_num(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// Run `sh` as root in the target container.
fn in_target(sh: &str) -> String {
    let out = std::process::Command::new("docker")
        .args([
            "compose",
            "-f",
            "../../scripts/conformance/ssh/compose.yaml",
        ])
        .args(["exec", "-T", "target", "sh", "-c", sh])
        .output()
        .expect("docker");
    assert!(
        out.status.success(),
        "{sh}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn carol_sftp() -> (Connected, Arc<SftpSession>) {
    let mut h = trusted(hop("127.0.0.1", TARGET, "carol", &[Login::Password]));
    h.password = Some(Zeroizing::new(PASSWORD.into()));
    let (c, _rx) = up(connect(vec![h], None, no_prompts()));
    let s = Arc::new(sftp_on(&c));
    (c, s)
}

fn sha256_file(p: &std::path::Path) -> String {
    use std::io::Read;
    let mut f = std::fs::File::open(p).unwrap();
    let mut ctx = ring::digest::Context::new(&ring::digest::SHA256);
    let mut buf = vec![0; 1 << 20];
    loop {
        let n = f.read(&mut buf).unwrap();
        if n == 0 {
            break;
        }
        ctx.update(&buf[..n]);
    }
    ctx.finish()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn remote_sha256(path: &str) -> String {
    in_target(&format!("sha256sum {path}"))
        .split_whitespace()
        .next()
        .unwrap()
        .to_owned()
}

/// Resident memory of this process, in bytes (Linux).
fn rss() -> Option<u64> {
    let s = std::fs::read_to_string("/proc/self/status").ok()?;
    let kb: u64 = s
        .lines()
        .find(|l| l.starts_with("VmRSS:"))?
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()?;
    Some(kb * 1024)
}

/// Run one Transfer to the end, cutting carol's connection `cuts` times along the way and
/// reconnecting each time, as a Pane would. Returns the seconds it took.
fn run_with_cuts(q: &Queue<SftpSession>, id: u64, cuts: u64, conns: &mut Vec<Connected>) -> f64 {
    let start = Instant::now();
    let base = rss();
    let mut peak = 0;
    let mut cut = 0;
    loop {
        let v = q.list().into_iter().find(|v| v.id == id).unwrap();
        if let (Some(b), Some(now)) = (base, rss()) {
            peak = peak.max(now.saturating_sub(b));
        }
        match v.state {
            TransferState::Done => break,
            TransferState::Failed { reason } => panic!("failed: {reason}"),
            TransferState::Waiting => {
                let (c, s) = carol_sftp();
                conns.push(c);
                q.attach("carol", s, "carol@target:22");
            }
            TransferState::Running
                if cut < cuts && v.total > 0 && v.done > v.total * (cut + 1) / (cuts + 1) =>
            {
                eprintln!("cutting at {} of {} bytes", v.done, v.total);
                // Anchored, so it does not match this very `sh -c` command line.
                in_target("pkill -KILL -f '^sshd: carol' || true");
                cut += 1;
            }
            _ => {}
        }
        assert!(
            start.elapsed() < Duration::from_secs(1800),
            "too slow: {v:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(cut, cuts, "every cut happened");
    eprintln!("extra memory at most {} MB", peak >> 20);
    assert!(peak < 64 << 20, "memory grew by {} MB", peak >> 20);
    start.elapsed().as_secs_f64()
}

#[test]
fn transfers_survive_cut_connections_byte_identical() {
    if !enabled() {
        return;
    }
    let _alone = timed();
    let mb = env_num("TERMINAX_TRANSFER_MB", 1024);
    let cuts = env_num("TERMINAX_CUTS", 1);
    in_target(&format!(
        "rm -rf /home/carol/up /home/carol/big.bin && mkdir /home/carol/up \
         && head -c {mb}M /dev/urandom > /home/carol/big.bin && chown -R carol:carol /home/carol"
    ));
    let want = remote_sha256("/home/carol/big.bin");
    let local = std::env::temp_dir().join(format!("terminax-big-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&local);
    std::fs::create_dir_all(&local).unwrap();

    let q: Queue<SftpSession> = Queue::new(|_| {});
    let mut conns = Vec::new();
    let (c, s) = carol_sftp();
    conns.push(c);
    q.attach("carol", s, "carol@target:22");
    let req = |direction, remote: &[u8], local: std::path::PathBuf| Request {
        group: "carol".into(),
        session: "carol@target".into(),
        profile: None,
        direction,
        remote: remote.to_vec(),
        local,
    };

    let down = q.add(req(
        Direction::Download,
        b"/home/carol/big.bin",
        local.clone(),
    ));
    let secs = run_with_cuts(&q, down, cuts, &mut conns);
    eprintln!(
        "download: {mb} MB in {secs:.1} s ({:.0} MB/s)",
        mb as f64 / secs
    );
    assert_eq!(sha256_file(&local.join("big.bin")), want, "download");

    let upl = q.add(req(
        Direction::Upload,
        b"/home/carol/up",
        local.join("big.bin"),
    ));
    let secs = run_with_cuts(&q, upl, cuts, &mut conns);
    eprintln!(
        "upload: {mb} MB in {secs:.1} s ({:.0} MB/s)",
        mb as f64 / secs
    );
    assert_eq!(remote_sha256("/home/carol/up/big.bin"), want, "upload");
    assert!(
        in_target("ls -a /home/carol/up")
            .lines()
            .all(|l| !l.ends_with(".terminax-part"))
    );

    if std::env::var_os("TERMINAX_COMPARE_SFTP").is_some() {
        in_target("rm -rf /home/carol/up");
        compare_with_openssh(&q, &local, mb, &mut conns);
    }
    std::fs::remove_dir_all(&local).unwrap();
    in_target("rm -rf /home/carol/up /home/carol/big.bin");
}

/// M6-05: open a 10 MB file for editing, save it, and see it arrive byte for byte; then see
/// the server's own change to it, which a save must ask about.
#[test]
fn editing_a_10_mb_file_round_trips_and_sees_the_servers_changes() {
    if !enabled() {
        return;
    }
    let _alone = timed();
    let path: &[u8] = b"/home/carol/edit/data.bin";
    in_target(
        "rm -rf /home/carol/edit && mkdir /home/carol/edit \
         && head -c 10M /dev/urandom > /home/carol/edit/data.bin && chown -R carol:carol /home/carol/edit",
    );
    let want = remote_sha256("/home/carol/edit/data.bin");
    let dir = EditDir::new(
        std::env::temp_dir().join(format!("terminax-edit-interop-{}", std::process::id())),
    )
    .unwrap();
    let copy = dir.make(1).unwrap();
    let q: Queue<SftpSession> = Queue::new(|_| {});
    let (_c, s) = carol_sftp();
    q.attach("carol", s.clone(), "carol@target:22");
    let req = |direction, remote: &[u8], local: std::path::PathBuf| Request {
        group: "carol".into(),
        session: "carol@target".into(),
        profile: None,
        direction,
        remote: remote.to_vec(),
        local,
    };
    let stamp = || Stamp::from(&block(s.stat(path, true)).unwrap());
    let base = stamp();

    let down = q.add(req(Direction::Download, path, copy.clone()));
    run_with_cuts(&q, down, 0, &mut Vec::new());
    let local = copy.join("data.bin");
    assert_eq!(sha256_file(&local), want, "the copy is byte for byte");

    let mut w = Watch::new(local.clone()).unwrap();
    let mut bytes = std::fs::read(&local).unwrap();
    bytes.extend_from_slice(b"edited\n");
    std::fs::write(&local, &bytes).unwrap();
    assert!(w.poll().unwrap().is_none(), "just written");
    let saved = w.poll().unwrap().expect("a save");
    assert_eq!(
        stamp(),
        base,
        "the server's file did not change: no question"
    );
    let up = q.add_with(
        req(Direction::Upload, b"/home/carol/edit", local.clone()),
        Some(Resolve::Overwrite),
    );
    run_with_cuts(&q, up, 0, &mut Vec::new());
    w.uploaded(&saved);
    assert_eq!(
        remote_sha256("/home/carol/edit/data.bin"),
        sha256_file(&local),
        "the save is byte for byte"
    );
    assert!(w.poll().unwrap().is_none(), "uploaded once");

    let base = stamp();
    in_target("echo other >> /home/carol/edit/data.bin");
    assert_ne!(stamp(), base, "someone else's change on the server is seen");

    drop(dir);
    assert!(!copy.exists(), "the copy is gone with the app");
    in_target("rm -rf /home/carol/edit");
}

/// Uncut download through the engine against OpenSSH's own `sftp` client, same file.
fn compare_with_openssh(
    q: &Queue<SftpSession>,
    local: &std::path::Path,
    mb: u64,
    conns: &mut Vec<Connected>,
) {
    let key = local.join("id_ed25519");
    std::fs::write(&key, ED25519).unwrap();
    #[cfg(unix)]
    std::fs::set_permissions(&key, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    // OpenSSH's client, one batch command, timed.
    let openssh = |cmd: String| {
        let start = Instant::now();
        let status = std::process::Command::new("sftp")
            .args(["-q", "-b", "-", "-P", &TARGET.to_string(), "-i"])
            .arg(&key)
            // The throwaway container on 127.0.0.1 gets fresh host keys on every start.
            .args(["-o", "StrictHostKeyChecking=no"])
            .args(["-o", "UserKnownHostsFile=/dev/null"])
            .arg("carol@127.0.0.1")
            .stdin(std::process::Stdio::piped())
            .spawn()
            .and_then(|mut c| {
                use std::io::Write;
                writeln!(c.stdin.take().unwrap(), "{cmd}")?;
                c.wait()
            })
            .expect("sftp");
        assert!(status.success(), "{cmd}");
        // Terminax syncs a download before naming it final; time the same for OpenSSH.
        if let Ok(f) = std::fs::File::open(local.join("openssh.bin")) {
            f.sync_all().unwrap();
        }
        start.elapsed().as_secs_f64()
    };
    let ours_dir = local.join("ours");
    std::fs::create_dir_all(&ours_dir).unwrap();
    in_target("mkdir -p /home/carol/up2 && chown carol /home/carol/up2");
    let cases = [
        (
            "download",
            Direction::Download,
            b"/home/carol/big.bin".to_vec(),
            ours_dir.clone(),
            format!(
                "get /home/carol/big.bin \"{}\"",
                local.join("openssh.bin").display()
            ),
        ),
        (
            "upload",
            Direction::Upload,
            b"/home/carol/up2".to_vec(),
            local.join("big.bin"),
            format!(
                "put \"{}\" /home/carol/up2/openssh.bin",
                local.join("big.bin").display()
            ),
        ),
    ];
    for (what, direction, remote, from, cmd) in cases {
        let id = q.add(Request {
            group: "carol".into(),
            session: "carol@target".into(),
            profile: None,
            direction,
            remote,
            local: from,
        });
        let ours = run_with_cuts(q, id, 0, conns);
        let theirs = openssh(cmd);
        let ratio = theirs / ours;
        eprintln!(
            "{what} throughput: Terminax {:.0} MB/s, OpenSSH sftp {:.0} MB/s ({:.0}%)",
            mb as f64 / ours,
            mb as f64 / theirs,
            ratio * 100.0
        );
        assert!(ratio >= 0.8, "{what} below 80% of OpenSSH sftp");
        // Each copy is as big as the file: keep the disk free for the next.
        let _ = std::fs::remove_dir_all(&ours_dir);
        let _ = std::fs::remove_file(local.join("openssh.bin"));
        in_target("rm -rf /home/carol/up2/*");
        std::fs::create_dir_all(&ours_dir).unwrap();
    }
    in_target("rm -rf /home/carol/up2");
}

// Server Stats (M4-07): the sampling loop on the same connection, read against the container.

/// The next figures, with the time they arrived.
fn next_stats(rx: &Receiver<stats::Event>) -> (stats::Stats, Instant) {
    match rx.recv_timeout(Duration::from_secs(15)) {
        Ok(stats::Event::Stats(s)) => (s, Instant::now()),
        Ok(other) => panic!("expected figures, got {other:?}"),
        Err(e) => panic!("no figures: {e}"),
    }
}

/// The container's own count of bytes received on eth0.
fn eth0_rx() -> u64 {
    let dev = in_target("cat /proc/net/dev");
    let line = dev
        .lines()
        .find(|l| l.trim_start().starts_with("eth0:"))
        .expect("eth0");
    line.split_once(':')
        .unwrap()
        .1
        .split_whitespace()
        .next()
        .unwrap()
        .parse()
        .unwrap()
}

fn within(what: &str, ours: f64, theirs: f64, tolerance: f64) {
    let off = (ours - theirs).abs() / theirs.max(1.0);
    assert!(
        off <= tolerance,
        "{what}: ours {ours}, the server's {theirs} ({:.1}% off)",
        off * 100.0
    );
}

#[test]
fn server_stats_match_the_server_and_leave_nothing_behind() {
    if !enabled() {
        return;
    }
    let mut h = alice(&[Login::Password]);
    h.password = Some(Zeroizing::new(PASSWORD.into()));
    let (c, _events) = up(connect(vec![h], None, no_prompts()));
    let s = sftp_on(&c);
    in_target("touch /tmp/.stats-mark && sleep 1.1");

    let (tx, rx) = mpsc::channel();
    let (stop, stopped) = tokio::sync::oneshot::channel();
    ssh::runtime().spawn(stats::run(c.link.clone(), stopped, move |e| {
        drop(tx.send(e))
    }));
    let (first, _) = next_stats(&rx);

    // Memory and load, against what the server says itself.
    let meminfo = in_target("cat /proc/meminfo");
    let kib = |key: &str| -> f64 {
        let l = meminfo.lines().find(|l| l.starts_with(key)).unwrap();
        l.split_whitespace().nth(1).unwrap().parse::<f64>().unwrap() * 1024.0
    };
    assert_eq!(first.mem.total as f64, kib("MemTotal:"));
    within(
        "available memory",
        first.mem.available as f64,
        kib("MemAvailable:"),
        0.05,
    );
    let load: f64 = in_target("cat /proc/loadavg")
        .split_whitespace()
        .next()
        .unwrap()
        .parse()
        .unwrap();
    assert!(
        (first.load[0] as f64 - load).abs() <= (load * 0.05).max(0.3),
        "load {} vs {load}",
        first.load[0]
    );
    assert!(!first.cores.is_empty() && (0.0..=100.0).contains(&first.cpu));

    // A 40 MB burst over SFTP into /dev/null: what we add up from the rates matches the
    // container's own counter over the same samples.
    let (_, mut t) = next_stats(&rx);
    let before = eth0_rx();
    let f = block(s.open_write(b"/dev/null", false)).unwrap();
    let chunk = vec![0u8; 32 * 1024];
    for i in 0..1280u64 {
        block(s.write(&f, i * chunk.len() as u64, chunk.clone())).unwrap();
    }
    block(s.close(f)).unwrap();
    let mut summed = 0.0;
    for _ in 0..2 {
        let (st, at) = next_stats(&rx);
        summed += st.net_rx * at.duration_since(t).as_secs_f64();
        t = at;
    }
    let counted = (eth0_rx() - before) as f64;
    assert!(counted > 40e6, "the burst went elsewhere: {counted}");
    within("received bytes", summed, counted, 0.05);

    // Disks come from their own loop: the container's bind mounts, fresh.
    let disks = loop {
        let (st, _) = next_stats(&rx);
        if !st.disks.is_empty() {
            break st;
        }
    };
    assert!(!disks.disks_stale);
    assert!(
        disks.disks.iter().any(|d| d.mount.starts_with("/etc/")),
        "{:?}",
        disks.disks
    );

    // The loops' cost on the server: their own and their children's CPU time over 20 s.
    let pids = [
        in_target("pgrep -o -f '[@]@NOTLINUX'").trim().to_owned(),
        in_target("pgrep -o -f '[@]@D; df'").trim().to_owned(),
    ];
    let cpu = |pid: &str| -> f64 {
        let stat = in_target(&format!("cat /proc/{pid}/stat"));
        let after_name = &stat[stat.rfind(')').unwrap() + 2..];
        let f: Vec<f64> = after_name
            .split_whitespace()
            .map(|x| x.parse().unwrap_or(0.0))
            .collect();
        // utime, stime, cutime, cstime are fields 14-17, here 11-14 (from the state field on).
        f[11] + f[12] + f[13] + f[14]
    };
    let total = || pids.iter().map(|p| cpu(p)).sum::<f64>();
    let (c0, w0) = (total(), Instant::now());
    std::thread::sleep(Duration::from_secs(20));
    let ticks: f64 = in_target("getconf CLK_TCK").trim().parse().unwrap();
    let share = (total() - c0) / ticks / w0.elapsed().as_secs_f64();
    eprintln!("Server Stats loops: {:.3}% of one core", share * 100.0);
    assert!(share < 0.01, "{:.2}% of a core", share * 100.0);

    // Nothing written on the server: no file newer than the mark outside /proc, /sys, /run, /dev
    // and the logs (sshd records the login there). Other tests running alongside write alice's
    // shell history (which also touches her home folder's own time), her .Xauthority (sshd, for
    // the X11 test) and carol's transfers.
    let newer = in_target(
        "find / -xdev \\( -path /proc -o -path /sys -o -path /run -o -path /dev -o -path /var/log \\) \
         -prune -o -path /home/carol -prune -o -newer /tmp/.stats-mark ! -name .bash_history ! -name .Xauthority ! -path /home/alice -print 2>/dev/null; rm -f /tmp/.stats-mark",
    );
    assert_eq!(newer.trim(), "", "files appeared on the server");

    // A hung df (a dead network mount): the other figures keep coming, the disks are kept and
    // marked stale, and they are fresh again once df answers.
    in_target("touch /tmp/df-hang");
    let start = Instant::now();
    let stale = loop {
        let (st, _) = next_stats(&rx);
        if st.disks_stale {
            break st;
        }
        assert!(
            start.elapsed() < stats::DF_STALL + Duration::from_secs(15),
            "never stale"
        );
    };
    assert!(start.elapsed() >= stats::DF_STALL - Duration::from_secs(10));
    // The disks df gave last are kept unchanged (the runner's own disk use moves, so they
    // need not equal the first figures), while the other figures keep coming.
    let mounts = |d: &[stats::Disk]| d.iter().map(|d| d.mount.clone()).collect::<Vec<_>>();
    assert_eq!(mounts(&stale.disks), mounts(&disks.disks));
    let (again, _) = next_stats(&rx);
    assert!(again.disks_stale);
    assert_eq!(again.disks, stale.disks, "the last figures, kept");
    assert!(
        again.mem.total > 0 && again.uptime >= stale.uptime,
        "the other figures still come"
    );
    in_target("rm -f /tmp/df-hang");
    let start = Instant::now();
    while next_stats(&rx).0.disks_stale {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "never fresh again"
        );
    }

    // Both loops stop with their channels, at their next write: within one sleep (10 s for
    // disks). (`[@]` keeps pgrep from matching its own `sh -c`.)
    let _ = stop.send(());
    let start = Instant::now();
    while !in_target("pgrep -f '[@]@NOTLINUX|[@]@D; df' || true")
        .trim()
        .is_empty()
    {
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "a loop outlived its channel"
        );
        std::thread::sleep(Duration::from_millis(500));
    }
}

mod forwards {
    use super::*;
    use terminax_core::profile::{Forward, ForwardKind};
    use terminax_core::ssh::forward::{Forwards, State, Status};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn free_port() -> u16 {
        std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    }

    fn fwd(kind: ForwardKind, listen_port: u16, host: &str, target_port: u16) -> Forward {
        Forward {
            kind,
            listen_port,
            all_interfaces: false,
            target_host: host.into(),
            target_port,
        }
    }

    /// Start `f` on `c`, waiting until it listens.
    fn listening(c: &Connected, f: Forward) -> Forwards {
        let (tx, rx) = mpsc::channel::<Status>();
        let fw = Forwards::new(c.link.clone(), Arc::new(move |s| drop(tx.send(s.clone()))));
        fw.add(f).unwrap();
        loop {
            match rx.recv_timeout(Duration::from_secs(10)).unwrap().state {
                State::Listening => return fw,
                State::Failed { reason } => panic!("{reason}"),
                _ => {}
            }
        }
    }

    /// The first bytes `port` sends after `send`, through SOCKS5 to `socks` if given.
    fn first_bytes(port: u16, socks: Option<(&str, u16)>, send: &[u8]) -> String {
        block(async {
            let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port))
                .await
                .unwrap();
            if let Some((host, p)) = socks {
                // A SOCKS5 client written out by hand, independent of ours (net.rs).
                s.write_all(&[5, 1, 0]).await.unwrap();
                let mut r = [0u8; 2];
                s.read_exact(&mut r).await.unwrap();
                let mut req = vec![5, 1, 0, 3, host.len() as u8];
                req.extend(host.as_bytes());
                req.extend(p.to_be_bytes());
                s.write_all(&req).await.unwrap();
                let mut r = [0u8; 10];
                s.read_exact(&mut r).await.unwrap();
                assert_eq!(r[1], 0, "the server reached {host}:{p}");
            }
            s.write_all(send).await.unwrap();
            let mut b = vec![0u8; 256];
            let n = tokio::time::timeout(Duration::from_secs(10), s.read(&mut b))
                .await
                .unwrap()
                .unwrap();
            String::from_utf8_lossy(&b[..n]).into_owned()
        })
    }

    #[test]
    fn local_forward_reaches_a_service_inside_the_server() {
        if !enabled() {
            return;
        }
        let mut h = alice(&[Login::Key]);
        h.key = Some(key(ED25519));
        let (c, _rx) = up(connect(vec![h], None, no_prompts()));
        let port = free_port();
        let _fw = listening(&c, fwd(ForwardKind::Local, port, "127.0.0.1", 22));
        let banner = first_bytes(port, None, b"");
        assert!(banner.starts_with("SSH-2.0-OpenSSH"), "{banner:?}");
    }

    #[test]
    fn remote_forward_reaches_a_listener_here() {
        if !enabled() {
            return;
        }
        // An echo server here, reached from inside the container.
        let l = block(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
        let echo = l.local_addr().unwrap().port();
        ssh::runtime().spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                tokio::spawn(async move {
                    let (mut r, mut w) = s.split();
                    let _ = tokio::io::copy(&mut r, &mut w).await;
                });
            }
        });
        let mut h = alice(&[Login::Key]);
        h.key = Some(key(ED25519));
        let (mut c, rx) = up(connect(vec![h], None, no_prompts()));
        let remote = 7000 + (std::process::id() % 1000) as u16;
        let _fw = listening(&c, fwd(ForwardKind::Remote, remote, "127.0.0.1", echo));
        // The arithmetic only happens on the far side of the forward, so an echoed command line
        // cannot match.
        let cmd = format!(
            "exec 3<>/dev/tcp/127.0.0.1/{remote}; echo REMOTE-$((6*7)) >&3; head -1 <&3; exec 3>&-\n"
        );
        c.session.write(cmd.as_bytes()).unwrap();
        let (out, _) = read_until(&c, &rx, "REMOTE-42", Duration::from_secs(10));
        assert!(out.contains("REMOTE-42"), "{out}");
    }

    #[test]
    fn dynamic_forward_serves_an_http_client() {
        if !enabled() {
            return;
        }
        // `web` resolves only on the containers' network: the server makes the connection.
        let mut h = trusted(hop("127.0.0.1", JUMP, "alice", &[Login::Key]));
        h.key = Some(key(ED25519));
        let (c, _rx) = up(connect(vec![h], None, no_prompts()));
        let port = free_port();
        let _fw = listening(&c, fwd(ForwardKind::Dynamic, port, "", 0));
        let reply = first_bytes(
            port,
            Some(("web", 8080)),
            b"GET /hostname HTTP/1.0\r\nHost: web\r\n\r\n",
        );
        assert!(
            reply.starts_with("HTTP/1.") && reply.contains(" 200 "),
            "{reply:?}"
        );
    }
}

/// SSH and SFTP through a SOCKS5 proxy, without and with a login; a wrong proxy password
/// never reaches the server (ADR 0013).
#[test]
fn through_a_socks5_proxy() {
    if !enabled() {
        return;
    }
    for proxy in [socks(None), socks(Some("proxy-pw"))] {
        let mut h = alice(&[Login::Password]);
        h.password = Some(Zeroizing::new(PASSWORD.into()));
        let (c, rx) = up(connect_via(proxy, vec![h], None, no_prompts()));
        let s = sftp_on(&c);
        assert!(
            !list(&s, b"/").unwrap().is_empty(),
            "SFTP lists through the proxy"
        );
        drop(s);
        shell_works(c, rx);
    }
    let mut h = alice(&[Login::Password]);
    h.password = Some(Zeroizing::new(PASSWORD.into()));
    let r = connect_via(socks(Some("wrong")), vec![h], None, no_prompts()).0;
    assert!(r.is_err(), "a wrong proxy password must fail");
}

/// X11 forwarding (M7-03) to the Xvfb container's display 99 (cookie ab×16): xdpyinfo on the
/// server reaches it through the Session, and a client that does not present the Session's
/// fake cookie is refused. Untrusted needs a cookie the X server makes (SECURITY extension),
/// which Xvfb does not honour; it runs against a real display when
/// TERMINAX_X11_UNTRUSTED_DISPLAY names one (e.g. `:0`, with its usual XAUTHORITY).
#[test]
fn x11_forwarding_reaches_xvfb() {
    if !enabled() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("terminax-x11-interop-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("Xauthority");
    let mut auth = 0u16.to_be_bytes().to_vec(); // FamilyInternet, 127.0.0.1, display 99
    for f in [
        &[127u8, 0, 0, 1][..],
        b"99",
        b"MIT-MAGIC-COOKIE-1",
        &[0xAB; 16],
    ] {
        auth.extend_from_slice(&(f.len() as u16).to_be_bytes());
        auth.extend_from_slice(f);
    }
    // Xlib (and so xauth) looks a loopback display up as FamilyLocal under this host's name.
    let host = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap();
    auth.extend_from_slice(&256u16.to_be_bytes());
    for f in [
        host.trim().as_bytes(),
        b"99",
        b"MIT-MAGIC-COOKIE-1",
        &[0xAB; 16],
    ] {
        auth.extend_from_slice(&(f.len() as u16).to_be_bytes());
        auth.extend_from_slice(f);
    }
    std::fs::write(&file, auth).unwrap();
    let mut runs = vec![(true, "127.0.0.1:99".to_owned(), Some(file.clone()))];
    match std::env::var("TERMINAX_X11_UNTRUSTED_DISPLAY") {
        Ok(d) => runs.push((false, d, None)),
        Err(_) => eprintln!("untrusted X11: set TERMINAX_X11_UNTRUSTED_DISPLAY to test it"),
    }
    for (trusted, display, cookies) in runs {
        let x = terminax_core::x11::X11::prepare(Some(&display), trusted, cookies, |_| {})
            .unwrap_or_else(|e| panic!("trusted={trusted}: {e}"));
        let mut h = alice(&[Login::Password]);
        h.password = Some(Zeroizing::new(PASSWORD.into()));
        let (mut c, rx) = up(connect_x11(
            Default::default(),
            vec![h],
            None,
            no_prompts(),
            Some(x),
        ));
        c.session
            .write(b"xdpyinfo | grep -c 'vendor string'; XAUTHORITY=/dev/null xdpyinfo >/dev/null 2>&1; echo refused=$?; exit\n")
            .unwrap();
        let (out, _) = read_until(&c, &rx, "refused=", Duration::from_secs(20));
        let (out2, _) = read_until(&c, &rx, "", Duration::from_secs(2));
        let out = out + &out2;
        assert!(
            out.contains(&format!("X11 forwarding to {display}")),
            "{out}"
        );
        assert!(
            out.split(['\r', '\n']).any(|l| l == "1"),
            "trusted={trusted}: xdpyinfo reached Xvfb: {out}"
        );
        assert!(out.contains("refused=1"), "no cookie, no display: {out}");
    }
    let _ = std::fs::remove_dir_all(dir);
}
