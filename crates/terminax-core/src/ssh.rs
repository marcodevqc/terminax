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
    /// OpenSSH public key line without a comment, e.g. `ssh-ed25519 AAAA...`.
    pub key: String,
}

/// Why a connection did not become a Session. Never carries a password.
#[derive(Debug, Clone, PartialEq, serde::Serialize, thiserror::Error)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Failure {
    #[error("this host is not a Known Host yet")]
    #[serde(rename_all = "camelCase")]
    UnknownHost {
        key_type: String,
        fingerprint: String,
        /// What to store if the user trusts it.
        key: String,
    },
    #[error("the host key has changed")]
    #[serde(rename_all = "camelCase")]
    ChangedHost {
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

pub struct Options {
    pub target: Target,
    pub known: Option<KnownHost>,
    pub methods: Vec<Login>,
    /// A password saved in the Vault, tried before asking.
    pub password: Option<Zeroizing<String>>,
    pub key: Option<KeyMaterial>,
    pub agent_socket: Option<std::path::PathBuf>,
    pub prompter: Prompter,
    pub size: Size,
    pub flow: Arc<Flow>,
}

/// A logged-in Session, the method that worked, and what the user asked to save.
pub struct Connected {
    pub session: SshSession,
    pub method: Login,
    pub saves: Vec<Save>,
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

struct Checker {
    known: Option<PublicKey>,
    verdict: Arc<Mutex<Option<Verdict>>>,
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

/// Connect, check the host key, log in and start a shell. `status("authenticating")` is called
/// once the host is trusted. Events go to `on_event` from a reader thread, as for the local shell.
pub async fn connect(
    opts: Options,
    status: impl Fn(&str) + Send + 'static,
    on_event: impl FnMut(Event) + Send + 'static,
) -> std::result::Result<Connected, Failure> {
    let Options {
        target,
        known,
        methods,
        password,
        key,
        agent_socket,
        prompter,
        size,
        flow,
    } = opts;
    let known = match known {
        Some(k) => Some(
            PublicKey::from_openssh(&k.key).map_err(|_| Failure::Unreachable {
                reason: "the saved Known Host key is unreadable".into(),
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
    };
    let addr = (target.host.as_str(), target.port);
    let mut session =
        match tokio::time::timeout(CONNECT_TIMEOUT, client::connect(config, addr, handler)).await {
            Err(_) => {
                return Err(Failure::Unreachable {
                    reason: format!(
                        "no answer from {} within {} s",
                        target.host,
                        CONNECT_TIMEOUT.as_secs()
                    ),
                });
            }
            Ok(Ok(s)) => s,
            Ok(Err(e)) => {
                return Err(match verdict.lock().unwrap().take() {
                    Some(Verdict::Unknown(key)) => Failure::UnknownHost {
                        key_type: key.algorithm().as_str().to_owned(),
                        fingerprint: fingerprint(&key),
                        key: openssh_line(&key),
                    },
                    Some(Verdict::Changed { presented, known }) => Failure::ChangedHost {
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
    let bye = |s: client::Handle<Checker>| async move {
        let _ = s.disconnect(Disconnect::ByApplication, "", "en").await;
    };

    status("authenticating");
    let user = if target.user.is_empty() {
        local_user()
    } else {
        target.user.clone()
    };
    let creds = Creds {
        label: format!("{user}@{}", target.host),
        user,
        methods,
        password,
        key,
        agent_socket,
        prompter,
    };
    let (method, saves) = match auth::login(&mut session, creds).await {
        Ok(r) => r,
        Err(f) => {
            bye(session).await;
            return Err(f);
        }
    };

    let lost = |e: russh::Error| Failure::Unreachable {
        reason: format!("the server would not start a shell: {e}"),
    };
    let channel = session.channel_open_session().await.map_err(lost)?;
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
        let _ = tokio::time::timeout(Duration::from_secs(2), bye(session)).await;
    });

    let reader_flow = flow.clone();
    let mut on_event = on_event;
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
        method,
        saves,
    })
}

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
use auth::Creds;
pub use auth::{Answer, Field, KeyMaterial, Prompt, Prompter, Save, method_name};

#[cfg(test)]
pub(crate) mod fixture;

#[cfg(test)]
mod tests;
