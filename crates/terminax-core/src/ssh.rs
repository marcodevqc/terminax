//! SSH Sessions over russh (ADR 0006). russh is async; this module owns one tokio runtime and
//! keeps [`TerminalSession`] synchronous: `write` and `resize` only queue.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::thread;
use std::time::Duration;

use russh::client;
use russh::keys::{HashAlg, PublicKey, PublicKeyOrCertificate};
use russh::{ChannelMsg, Disconnect};
use tokio::runtime::Runtime;
use tokio::sync::{mpsc, oneshot};
use zeroize::Zeroizing;

use crate::flow::Flow;
use crate::local::MAX_QUEUED_INPUT;
use crate::profile::Login;
use crate::session::{Event, Size, TerminalSession};
use crate::{Error, Result};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

static RUNTIME: LazyLock<Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("terminax-ssh")
        .enable_all()
        .build()
        .expect("tokio runtime")
});

/// The runtime every SSH task runs on. Await work from another runtime by spawning it here.
pub fn runtime() -> &'static Runtime {
    &RUNTIME
}

/// A host key the user has trusted for `host:port`, kept in the Vault.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct KnownHost {
    pub host: String,
    pub port: u16,
    /// OpenSSH public key line without a comment, e.g. `ssh-ed25519 AAAA...`, or for an FTPS
    /// server's certificate [`TLS_PREFIX`] and its SHA-256 in hex (ADR 0010).
    pub key: String,
}

/// Starts the `key` of a trusted TLS certificate; no SSH key line does.
pub const TLS_PREFIX: &str = "tls-sha256 ";

impl KnownHost {
    /// An FTPS certificate, not an SSH host key: the two never stand in for each other.
    pub fn is_tls(&self) -> bool {
        self.key.starts_with(TLS_PREFIX)
    }
}

/// Why a connection did not become a Session. Never carries a password.
#[derive(Debug, Clone, PartialEq, serde::Serialize, thiserror::Error)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Failure {
    /// `host` and `port` name the hop that answered: a Jump Host, or the destination.
    #[error("{host} is not a Known Host yet")]
    #[serde(rename_all = "camelCase")]
    UnknownHost {
        host: String,
        port: u16,
        key_type: String,
        fingerprint: String,
        /// What to store if the user trusts it.
        key: String,
    },
    #[error("the host key of {host} has changed")]
    #[serde(rename_all = "camelCase")]
    ChangedHost {
        host: String,
        port: u16,
        key_type: String,
        fingerprint: String,
        known_fingerprint: String,
    },
    /// Every login method was tried; `detail` says why each did not work.
    #[error("no login method worked ({detail})")]
    AuthFailed { detail: String },
    #[error("cancelled")]
    Cancelled,
    #[error("{reason}")]
    Unreachable { reason: String },
    #[error("{reason}")]
    Other { reason: String },
}

pub struct Target {
    pub host: String,
    pub port: u16,
    /// Empty means the local user name.
    pub user: String,
}

/// One SSH server on the way: a Jump Host or the destination, each with its own Known Host
/// and login.
pub struct Hop {
    pub target: Target,
    pub known: Option<KnownHost>,
    pub methods: Vec<Login>,
    /// A password saved in the Vault, tried before asking.
    pub password: Option<Zeroizing<String>>,
    pub key: Option<KeyMaterial>,
}

pub struct Options {
    /// The Proxy Route, for the first hop only: later hops travel inside SSH (ADR 0013).
    pub route: crate::net::Via,
    /// Jump Hosts first, outermost first; the destination last. Each inner hop's connection
    /// runs over a `direct-tcpip` channel of the one before it.
    pub hops: Vec<Hop>,
    pub agent_socket: Option<std::path::PathBuf>,
    pub prompter: Prompter,
    pub size: Size,
    pub flow: Arc<Flow>,
    /// X11 forwarding for the destination (M7-03), prepared by the caller, or why it could
    /// not be (shown in the Pane; the Session goes ahead without it).
    pub x11: Option<std::result::Result<Arc<crate::x11::X11>, String>>,
}

/// A logged-in Session, the method that logged in to the destination, and what the user asked
/// to save, each with the index of its hop.
pub struct Connected {
    pub session: SshSession,
    /// Opens more channels (SFTP) on the destination's connection; they end with the Session.
    pub link: Link,
    pub method: Login,
    pub saves: Vec<(usize, Save)>,
}

pub fn fingerprint(key: &PublicKey) -> String {
    key.fingerprint(HashAlg::Sha256).to_string()
}

/// `ssh-ed25519 AAAA...`, without the comment.
pub fn openssh_line(key: &PublicKey) -> String {
    PublicKey::new(key.key_data().clone(), "")
        .to_openssh()
        .unwrap_or_default()
        .trim()
        .to_owned()
}

#[derive(Debug, Clone)]
enum Verdict {
    Unknown(PublicKey),
    Changed {
        presented: PublicKey,
        known: PublicKey,
    },
}

pub(crate) struct Checker {
    known: Option<PublicKey>,
    verdict: Arc<Mutex<Option<Verdict>>>,
    /// Remote forwards asked of this hop; a forwarded channel for any other is refused.
    remotes: forward::Remotes,
    /// X11 forwarding asked of this hop; without it every X11 channel is refused.
    x11: Option<Arc<crate::x11::X11>>,
}

impl client::Handler for Checker {
    type Error = russh::Error;

    /// Runs during key exchange, so the decision is made before any credential is sent.
    async fn check_server_key(
        &mut self,
        presented: &PublicKeyOrCertificate,
    ) -> std::result::Result<bool, Self::Error> {
        // shortcut: host certificates are refused until a ticket asks for CA trust.
        let PublicKeyOrCertificate::PublicKey { key, .. } = presented else {
            return Ok(false);
        };
        let verdict = match &self.known {
            Some(k) if k.key_data() == key.key_data() => return Ok(true),
            Some(k) => Verdict::Changed {
                presented: key.clone(),
                known: k.clone(),
            },
            None => Verdict::Unknown(key.clone()),
        };
        *self.verdict.lock().unwrap() = Some(verdict);
        Ok(false)
    }

    /// ADR 0017: only for a remote forward this Session asked for, never otherwise.
    async fn server_channel_open_forwarded_tcpip(
        &mut self,
        channel: russh::Channel<client::Msg>,
        connected_address: &str,
        connected_port: u32,
        _: &str,
        _: u32,
        reply: client::ChannelOpenHandle,
        _: &mut client::Session,
    ) -> std::result::Result<(), Self::Error> {
        let to = self
            .remotes
            .lock()
            .unwrap()
            .get(&(connected_address.to_owned(), connected_port))
            .cloned();
        match to {
            Some(tx) => {
                reply.accept().await;
                let _ = tx.send(channel); // a forward stopping meanwhile drops (closes) it
            }
            None => {
                reply
                    .reject(russh::ChannelOpenFailure::AdministrativelyProhibited)
                    .await
            }
        }
        Ok(())
    }

    async fn server_channel_open_x11(
        &mut self,
        channel: russh::Channel<client::Msg>,
        _: &str,
        _: u32,
        reply: client::ChannelOpenHandle,
        _: &mut client::Session,
    ) -> std::result::Result<(), Self::Error> {
        self.x11_channel(channel, reply).await;
        Ok(())
    }
}

/// Asks for X11 forwarding (several connections, the fake cookie) and waits for the answer,
/// which comes before any shell output.
async fn ask_x11(
    channel: &mut russh::Channel<client::Msg>,
    x: &crate::x11::X11,
) -> std::result::Result<(), String> {
    channel
        .request_x11(true, false, crate::x11::MIT, x.fake_hex(), x.display.screen)
        .await
        .map_err(|e| e.to_string())?;
    let answer = async {
        while let Some(m) = channel.wait().await {
            match m {
                ChannelMsg::Success => return Ok(()),
                ChannelMsg::Failure => {
                    return Err(
                        "the server refused it (X11Forwarding no, or no xauth there)".to_owned(),
                    );
                }
                _ => {}
            }
        }
        Err("the Session ended".to_owned())
    };
    tokio::time::timeout(Duration::from_secs(10), answer)
        .await
        .unwrap_or_else(|_| Err("the server did not answer".into()))
}

impl Checker {
    /// russh accepts X11 channels by default: here one is refused unless this Session asked
    /// for forwarding and the server agreed, and its cookie is checked before any byte passes.
    async fn x11_channel(
        &self,
        channel: russh::Channel<client::Msg>,
        reply: client::ChannelOpenHandle,
    ) {
        match self.x11.clone().filter(|x| x.is_on()) {
            Some(x) => {
                reply.accept().await;
                tokio::spawn(x.serve(channel.into_stream()));
            }
            None => {
                reply
                    .reject(russh::ChannelOpenFailure::AdministrativelyProhibited)
                    .await
            }
        }
    }
}

enum Cmd {
    Data(Vec<u8>),
    Resize(Size),
}

fn local_user() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_default()
}

type Handle = client::Handle<Checker>;

async fn bye(s: &Handle) {
    let _ = s.disconnect(Disconnect::ByApplication, "", "en").await;
}

/// `user@host` as shown in prompts and messages.
fn hop_label(t: &Target) -> String {
    let user = if t.user.is_empty() {
        local_user()
    } else {
        t.user.clone()
    };
    format!("{user}@{}", t.host)
}

/// Says which Jump Host a failure came from. Host key failures already name their host.
fn on_jump(f: Failure, label: &str) -> Failure {
    match f {
        Failure::AuthFailed { detail } => Failure::AuthFailed {
            detail: format!("Jump Host {label}: {detail}"),
        },
        Failure::Unreachable { reason } => Failure::Unreachable {
            reason: format!("Jump Host {label}: {reason}"),
        },
        Failure::Other { reason } => Failure::Other {
            reason: format!("Jump Host {label}: {reason}"),
        },
        f => f,
    }
}

/// Connect one hop (directly, or through `via`), check its host key and log in.
async fn open_hop(
    hop: Hop,
    // The route for the first hop, or the Jump Host the hop's connection runs through.
    via: std::result::Result<&crate::net::Via, &Handle>,
    remotes: &forward::Remotes,
    x11: Option<Arc<crate::x11::X11>>,
    agent_socket: Option<std::path::PathBuf>,
    prompter: Prompter,
    status: &(impl Fn(&str) + Send),
) -> std::result::Result<(Handle, Login, Vec<Save>), Failure> {
    let Hop {
        target,
        known,
        methods,
        password,
        key,
    } = hop;
    let known = match known {
        Some(k) => Some(
            PublicKey::from_openssh(&k.key).map_err(|_| Failure::Unreachable {
                reason: format!("the saved Known Host key of {} is unreadable", target.host),
            })?,
        ),
        None => None,
    };
    let verdict = Arc::new(Mutex::new(None));
    let config = Arc::new(client::Config {
        keepalive_interval: Some(Duration::from_secs(30)),
        keepalive_max: 3,
        nodelay: true,
        ..Default::default()
    });
    let handler = Checker {
        known,
        verdict: verdict.clone(),
        remotes: remotes.clone(),
        x11,
    };
    let (host, port) = (target.host.clone(), target.port);
    // The first hop dials on the Proxy Route (ADR 0013); its own timeouts cover the dial, and a
    // Tor bootstrap is not cut short by the handshake's.
    let first = match via {
        Ok(route) => Some(crate::net::dial(route, &host, port).await?),
        Err(_) => None,
    };
    // The error says whether the Jump Host could not open the channel (true) or the hop itself
    // failed: refused its key, or did not answer.
    let transport = async {
        match (via, first) {
            (Ok(_), Some(stream)) => client::connect_stream(config, stream, handler)
                .await
                .map_err(|e| (false, e)),
            (Err(outer), _) => {
                let ch = outer
                    .channel_open_direct_tcpip(host.clone(), port.into(), "127.0.0.1", 0)
                    .await
                    .map_err(|e| (true, e))?;
                client::connect_stream(config, ch.into_stream(), handler)
                    .await
                    .map_err(|e| (false, e))
            }
            (Ok(_), None) => unreachable!("dialled above"),
        }
    };
    let mut session = match tokio::time::timeout(CONNECT_TIMEOUT, transport).await {
        Err(_) => {
            return Err(Failure::Unreachable {
                reason: format!(
                    "no answer from {host} within {} s",
                    CONNECT_TIMEOUT.as_secs()
                ),
            });
        }
        Ok(Ok(s)) => s,
        Ok(Err((true, e))) => {
            return Err(Failure::Unreachable {
                reason: format!("the Jump Host could not reach {host}:{port} ({e})"),
            });
        }
        Ok(Err((false, e))) => {
            return Err(match verdict.lock().unwrap().take() {
                Some(Verdict::Unknown(key)) => Failure::UnknownHost {
                    host,
                    port,
                    key_type: key.algorithm().as_str().to_owned(),
                    fingerprint: fingerprint(&key),
                    key: openssh_line(&key),
                },
                Some(Verdict::Changed { presented, known }) => Failure::ChangedHost {
                    host,
                    port,
                    key_type: presented.algorithm().as_str().to_owned(),
                    fingerprint: fingerprint(&presented),
                    known_fingerprint: fingerprint(&known),
                },
                None => Failure::Unreachable {
                    reason: e.to_string(),
                },
            });
        }
    };
    status("authenticating");
    let user = if target.user.is_empty() {
        local_user()
    } else {
        target.user.clone()
    };
    let creds = Creds {
        label: hop_label(&target),
        user,
        methods,
        password,
        key,
        agent_socket,
        prompter,
    };
    match auth::login(&mut session, creds).await {
        Ok((method, saves)) => Ok((session, method, saves)),
        Err(f) => {
            bye(&session).await;
            Err(f)
        }
    }
}

/// Connects and logs in to each hop in turn, outermost first, each over a `direct-tcpip`
/// channel of the one before. With `destination` the last hop is the Session's server, the only
/// one asked to forward or given X11; otherwise every hop is a Jump Host (a [`JumpChain`]).
#[allow(clippy::too_many_arguments)]
async fn open_chain(
    route: &crate::net::Via,
    hops: Vec<Hop>,
    destination: bool,
    remotes: &forward::Remotes,
    x11: Option<Arc<crate::x11::X11>>,
    agent_socket: Option<std::path::PathBuf>,
    prompter: Prompter,
    status: &(impl Fn(&str) + Send),
) -> std::result::Result<(Vec<Handle>, Login, Vec<(usize, Save)>), Failure> {
    let n = hops.len();
    let no_remotes = forward::Remotes::default();
    // Every hop so far, outermost first; each carries the next one's connection.
    let mut chain: Vec<Handle> = Vec::with_capacity(n);
    let mut saves = Vec::new();
    let mut method = Login::Password;
    for (i, hop) in hops.into_iter().enumerate() {
        if i > 0 {
            status("connecting");
        }
        let last = destination && i + 1 == n;
        let label = hop_label(&hop.target);
        match open_hop(
            hop,
            chain.last().map_or(Ok(route), Err),
            // Only the destination is asked to forward; a Jump Host's offers are all refused.
            if last { remotes } else { &no_remotes },
            x11.clone().filter(|_| last),
            agent_socket.clone(),
            prompter.clone(),
            status,
        )
        .await
        {
            Ok((h, m, s)) => {
                chain.push(h);
                method = m;
                saves.extend(s.into_iter().map(|s| (i, s)));
            }
            Err(f) => {
                for h in chain.into_iter().rev() {
                    bye(&h).await;
                }
                return Err(if last { f } else { on_jump(f, &label) });
            }
        }
    }
    Ok((chain, method, saves))
}

/// Jump Hosts held open for a VNC or RDP Session: each dial through it
/// ([`crate::net::Via::Ssh`]) opens a `direct-tcpip` channel on the last one. The hops close
/// when the last stream and the `Via` holding it are gone.
pub struct JumpChain {
    chain: Vec<Handle>,
}

impl JumpChain {
    /// Boxed as Send with a named lifetime: rustc cannot prove russh's channel future Send
    /// through `net::dial` otherwise.
    pub(crate) fn open<'a>(
        self: &'a Arc<Self>,
        host: &'a str,
        port: u16,
    ) -> std::pin::Pin<
        Box<dyn Future<Output = std::result::Result<crate::net::Stream, Failure>> + Send + 'a>,
    > {
        Box::pin(self.open_inner(host, port))
    }

    async fn open_inner(
        self: &Arc<Self>,
        host: &str,
        port: u16,
    ) -> std::result::Result<crate::net::Stream, Failure> {
        let last = self.chain.last().expect("a JumpChain has a Jump Host");
        let open = last.channel_open_direct_tcpip(host, port.into(), "127.0.0.1", 0);
        let ch = tokio::time::timeout(CONNECT_TIMEOUT, open)
            .await
            .map_err(|_| Failure::Unreachable {
                reason: format!("the Jump Host did not reach {host}:{port} in time"),
            })?
            .map_err(|e| Failure::Unreachable {
                reason: format!("the Jump Host could not reach {host}:{port} ({e})"),
            })?;
        Ok(Box::new(JumpStream {
            inner: ch.into_stream(),
            _chain: self.clone(),
        }))
    }
}

impl Drop for JumpChain {
    fn drop(&mut self) {
        let chain = std::mem::take(&mut self.chain);
        // Innermost first: each Jump Host carries the connection inside it.
        RUNTIME.spawn(async move {
            for h in chain.into_iter().rev() {
                let _ = tokio::time::timeout(Duration::from_secs(2), bye(&h)).await;
            }
        });
    }
}

/// A stream through a [`JumpChain`], keeping its Jump Hosts open while it lives.
struct JumpStream {
    inner: russh::ChannelStream<client::Msg>,
    _chain: Arc<JumpChain>,
}

impl tokio::io::AsyncRead for JumpStream {
    fn poll_read(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.get_mut().inner).poll_read(cx, buf)
    }
}

impl tokio::io::AsyncWrite for JumpStream {
    fn poll_write(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &[u8],
    ) -> std::task::Poll<std::io::Result<usize>> {
        std::pin::Pin::new(&mut self.get_mut().inner).poll_write(cx, buf)
    }
    fn poll_flush(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.get_mut().inner).poll_flush(cx)
    }
    fn poll_shutdown(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.get_mut().inner).poll_shutdown(cx)
    }
}

/// A logged-in [`JumpChain`] and what the user asked to save at each hop.
pub type Jumped = (Arc<JumpChain>, Vec<(usize, Save)>);

/// Logs in to `hops` (Jump Hosts, outermost first) for a VNC or RDP Session, and what the
/// user asked to save at each.
pub fn jump_chain(
    route: crate::net::Via,
    hops: Vec<Hop>,
    prompter: Prompter,
    status: impl Fn(&str) + Send + Sync + 'static,
) -> crate::net::BoxFuture<std::result::Result<Jumped, Failure>> {
    // Boxed as Send here, where rustc can prove it; callers spawn it.
    Box::pin(jump_chain_inner(route, hops, prompter, status))
}

async fn jump_chain_inner(
    route: crate::net::Via,
    hops: Vec<Hop>,
    prompter: Prompter,
    status: impl Fn(&str) + Send + Sync,
) -> std::result::Result<Jumped, Failure> {
    if hops.is_empty() {
        return Err(Failure::Other {
            reason: "no Jump Host to go through".into(),
        });
    }
    let none = forward::Remotes::default();
    let (chain, _, saves) =
        open_chain(&route, hops, false, &none, None, None, prompter, &status).await?;
    Ok((Arc::new(JumpChain { chain }), saves))
}

// shortcut: an unknown host key ends the attempt (UnknownHost) and trusting it reconnects the
// whole chain, so a Jump Host's login is asked again once per new hop behind it; ask inside the
// key exchange instead if that repeat bothers users of MFA Jump Hosts.
/// Connect through each Jump Host in turn, check every host key, log in at every hop and start
/// a shell at the last. `status("authenticating")` is called as each host is trusted. Events
/// go to `on_event` from a reader thread, as for the local shell.
pub async fn connect(
    opts: Options,
    status: impl Fn(&str) + Send + 'static,
    on_event: impl FnMut(Event) + Send + 'static,
) -> std::result::Result<Connected, Failure> {
    let Options {
        route,
        hops,
        agent_socket,
        prompter,
        size,
        flow,
        x11,
    } = opts;
    let mut note = None;
    let x11 = match x11 {
        Some(Err(why)) => {
            note = Some(format!("X11 is not forwarded: {why}"));
            None
        }
        Some(Ok(x)) => Some(x),
        None => None,
    };
    let n = hops.len();
    if n == 0 {
        return Err(Failure::Other {
            reason: "nothing to connect to".into(),
        });
    }
    let remotes = forward::Remotes::default();
    let (mut chain, method, saves) = open_chain(
        &route,
        hops,
        true,
        &remotes,
        x11.clone(),
        agent_socket,
        prompter,
        &status,
    )
    .await?;
    let session = Arc::new(chain.pop().expect("one Handle per hop"));
    let jumps = chain;
    let link = Link(session.clone(), remotes);

    let lost = |e: russh::Error| Failure::Unreachable {
        reason: format!("the server would not start a shell: {e}"),
    };
    let mut channel = session.channel_open_session().await.map_err(lost)?;
    channel
        .request_pty(
            false,
            "xterm-256color",
            size.cols.max(1).into(),
            size.rows.max(1).into(),
            0,
            0,
            &[],
        )
        .await
        .map_err(lost)?;
    if let Some(x) = &x11 {
        note = Some(match ask_x11(&mut channel, x).await {
            Ok(()) => {
                x.agreed();
                format!("X11 forwarding to {}", x.display.name)
            }
            Err(why) => format!("X11 is not forwarded: {why}"),
        });
    }
    channel.request_shell(false).await.map_err(lost)?;
    let (mut read, write) = channel.split();

    let (tx, mut rx) = mpsc::unbounded_channel::<Cmd>();
    let queued = Arc::new(AtomicUsize::new(0));
    let q = queued.clone();
    let (cancel, cancelled) = oneshot::channel::<()>();
    // The writer owns the connection. It hangs up when the queue ends or on close(), which
    // also interrupts a write stuck on a server that stopped reading.
    RUNTIME.spawn(async move {
        let work = async {
            while let Some(cmd) = rx.recv().await {
                let ok = match cmd {
                    Cmd::Data(d) => {
                        q.fetch_sub(d.len(), Ordering::SeqCst);
                        write.data(&d[..]).await.is_ok()
                    }
                    Cmd::Resize(s) => write
                        .window_change(s.cols.max(1).into(), s.rows.max(1).into(), 0, 0)
                        .await
                        .is_ok(),
                };
                if !ok {
                    break;
                }
            }
        };
        tokio::select! {
            _ = work => {}
            _ = cancelled => {}
        }
        let _ = tokio::time::timeout(Duration::from_secs(2), write.close()).await;
        let _ = tokio::time::timeout(Duration::from_secs(2), bye(&session)).await;
        // Innermost first: each Jump Host carries the connection inside it.
        for j in jumps.into_iter().rev() {
            let _ = tokio::time::timeout(Duration::from_secs(2), bye(&j)).await;
        }
    });

    let reader_flow = flow.clone();
    let mut on_event = on_event;
    if let Some(n) = note {
        on_event(Event::Data(format!("\x1b[2m{n}\x1b[0m\r\n").into_bytes()));
    }
    thread::Builder::new()
        .name("terminax-ssh-read".into())
        .spawn(move || {
            let mut code = None;
            // Blocking here (flow control) only stalls this thread; russh then stops reading
            // the socket once its channel buffer fills, which slows the server down.
            RUNTIME.block_on(async {
                while let Some(msg) = read.wait().await {
                    match msg {
                        ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. } => {
                            let n = data.len();
                            on_event(Event::Data(data.to_vec()));
                            if !reader_flow.produced(n) {
                                return;
                            }
                        }
                        ChannelMsg::ExitStatus { exit_status } => code = Some(exit_status),
                        ChannelMsg::Close => break,
                        _ => {}
                    }
                }
            });
            on_event(Event::Exit(code));
        })
        .map_err(|e| Failure::Unreachable {
            reason: e.to_string(),
        })?;

    Ok(Connected {
        session: SshSession {
            cancel: Some(cancel),
            tx: Some(tx),
            queued,
            flow,
            closed: false,
        },
        link,
        method,
        saves,
    })
}

/// The destination's connection, shared with the Session that owns it. Channels opened through
/// it (the SFTP subsystem) need no second login and close when the Session hangs up.
#[derive(Clone)]
pub struct Link(pub(crate) Arc<Handle>, pub(crate) forward::Remotes);

pub struct SshSession {
    cancel: Option<oneshot::Sender<()>>,
    tx: Option<mpsc::UnboundedSender<Cmd>>,
    queued: Arc<AtomicUsize>,
    flow: Arc<Flow>,
    closed: bool,
}

fn closed() -> Error {
    Error::Pty("session is closed".into())
}

impl TerminalSession for SshSession {
    fn write(&mut self, data: &[u8]) -> Result<()> {
        let tx = self.tx.as_ref().ok_or_else(closed)?;
        if self.queued.fetch_add(data.len(), Ordering::SeqCst) + data.len() > MAX_QUEUED_INPUT {
            self.queued.fetch_sub(data.len(), Ordering::SeqCst);
            return Err(Error::Pty("the server is not reading its input".into()));
        }
        tx.send(Cmd::Data(data.to_vec())).map_err(|_| closed())
    }

    fn resize(&mut self, size: Size) -> Result<()> {
        match &self.tx {
            Some(tx) => {
                let _ = tx.send(Cmd::Resize(size)); // a gone connection has nothing to resize
                Ok(())
            }
            None => Ok(()),
        }
    }

    fn ack(&self, n: usize) {
        self.flow.ack(n);
    }

    fn close(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;
        self.tx = None; // queued input is dropped, never sent to a closing Session
        if let Some(c) = self.cancel.take() {
            let _ = c.send(());
        }
        self.flow.close();
    }
}

impl Drop for SshSession {
    fn drop(&mut self) {
        self.close();
    }
}

mod auth;
pub mod forward;
use auth::Creds;
pub use auth::{Answer, Field, KeyMaterial, Prompt, Prompter, Save, method_name};

#[cfg(test)]
pub(crate) mod fixture;

#[cfg(test)]
mod tests;
