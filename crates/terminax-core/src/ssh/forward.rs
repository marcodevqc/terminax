//! Port Forwards on an SSH Session's connection (ADR 0017). Local and dynamic forwards listen
//! here, on loopback unless asked; remote ones ask the server to listen, and only the forwarded
//! channels this Session asked for are accepted. A forward that fails never ends the Session,
//! and dropping [`Forwards`] (closing the Session) stops them all and closes their listeners.

use std::collections::{BTreeMap, HashMap};
use std::io;
use std::sync::{Arc, Mutex};

use russh::Channel;
use russh::client::Msg;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::task::{JoinHandle, JoinSet};

use super::{Handle, Link, RUNTIME};
use crate::net::{self, Via, accept_socks5, reply_socks5};
use crate::profile::{Forward, ForwardKind};

/// Remote forwards this Session asked for, by the address and port the server listens on.
/// The SSH handler looks here before accepting a forwarded channel.
pub(crate) type Remotes = Arc<Mutex<HashMap<(String, u32), mpsc::UnboundedSender<Channel<Msg>>>>>;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum State {
    Starting,
    Listening,
    Failed { reason: String },
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub id: u32,
    pub forward: Forward,
    #[serde(flatten)]
    pub state: State,
    /// Connections open through it now.
    pub connections: usize,
}

/// Told of every change to a forward's status.
pub type Report = Arc<dyn Fn(&Status) + Send + Sync>;

struct Shared {
    status: Mutex<Status>,
    report: Report,
}

impl Shared {
    fn set(&self, f: impl FnOnce(&mut Status)) {
        let now = {
            let mut s = self.status.lock().unwrap();
            f(&mut s);
            s.clone()
        };
        (self.report)(&now);
    }

    fn state(&self, state: State) {
        self.set(|s| s.state = state);
    }
}

/// Counts one connection for as long as it lives.
struct Counted(Arc<Shared>);

impl Counted {
    fn new(s: &Arc<Shared>) -> Self {
        s.set(|s| s.connections += 1);
        Counted(s.clone())
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        self.0
            .set(|s| s.connections = s.connections.saturating_sub(1));
    }
}

struct Entry {
    shared: Arc<Shared>,
    task: Option<JoinHandle<()>>,
}

/// One Session's forwards.
pub struct Forwards {
    link: Link,
    report: Report,
    next: Mutex<u32>,
    live: Mutex<BTreeMap<u32, Entry>>,
}

impl Forwards {
    pub fn new(link: Link, report: Report) -> Self {
        Forwards {
            link,
            report,
            next: Mutex::new(0),
            live: Mutex::default(),
        }
    }

    /// Add `f` and start it; its status follows through the report.
    pub fn add(&self, f: Forward) -> crate::Result<u32> {
        f.validate()?;
        let mut live = self.live.lock().unwrap();
        if live.len() >= crate::profile::MAX_FORWARDS {
            return Err(crate::Error::Profile("up to 32 port forwards".into()));
        }
        let id = {
            let mut n = self.next.lock().unwrap();
            *n += 1;
            *n
        };
        let shared = Arc::new(Shared {
            status: Mutex::new(Status {
                id,
                forward: f,
                state: State::Stopped,
                connections: 0,
            }),
            report: self.report.clone(),
        });
        live.insert(id, Entry { shared, task: None });
        drop(live);
        self.start(id);
        Ok(id)
    }

    /// Start a stopped or failed forward again.
    pub fn start(&self, id: u32) {
        let mut live = self.live.lock().unwrap();
        let Some(e) = live.get_mut(&id) else { return };
        if e.task.as_ref().is_some_and(|t| !t.is_finished()) {
            return;
        }
        e.shared.state(State::Starting);
        e.task = Some(RUNTIME.spawn(run(self.link.clone(), e.shared.clone())));
    }

    /// Stop it: its listener closes and its connections end at once.
    pub fn stop(&self, id: u32) {
        if let Some(e) = self.live.lock().unwrap().get_mut(&id) {
            stop(e);
        }
    }

    pub fn remove(&self, id: u32) {
        if let Some(mut e) = self.live.lock().unwrap().remove(&id) {
            stop(&mut e);
        }
    }

    pub fn list(&self) -> Vec<Status> {
        self.live
            .lock()
            .unwrap()
            .values()
            .map(|e| e.shared.status.lock().unwrap().clone())
            .collect()
    }
}

fn stop(e: &mut Entry) {
    if let Some(t) = e.task.take() {
        t.abort();
    }
    e.shared.set(|s| {
        s.state = State::Stopped;
        s.connections = 0;
    });
}

impl Drop for Forwards {
    fn drop(&mut self) {
        for e in self.live.lock().unwrap().values_mut() {
            if let Some(t) = e.task.take() {
                t.abort();
            }
        }
    }
}

fn plain(e: &io::Error, port: u16) -> String {
    match e.kind() {
        io::ErrorKind::AddrInUse => format!("port {port} is already in use on this computer"),
        io::ErrorKind::PermissionDenied => {
            format!("port {port} needs administrator rights; choose one above 1023")
        }
        _ => format!("could not listen on port {port}: {e}"),
    }
}

/// Loopback (127.0.0.1 and, if there is one, ::1), or every interface.
async fn bind(all: bool, port: u16) -> Result<Vec<TcpListener>, String> {
    let (v4, v6) = if all {
        ("0.0.0.0", "::")
    } else {
        ("127.0.0.1", "::1")
    };
    let first = TcpListener::bind((v4, port))
        .await
        .map_err(|e| plain(&e, port))?;
    let mut out = vec![first];
    // A dual-stack "::" may already cover v4 on some systems; v4 alone is enough.
    if let Ok(l) = TcpListener::bind((v6, port)).await {
        out.push(l);
    }
    Ok(out)
}

async fn run(link: Link, shared: Arc<Shared>) {
    let f = shared.status.lock().unwrap().forward.clone();
    let failed = match f.kind {
        ForwardKind::Local | ForwardKind::Dynamic => {
            match bind(f.all_interfaces, f.listen_port).await {
                Ok(ls) => {
                    shared.state(State::Listening);
                    serve(link, ls, &shared, f).await
                }
                Err(reason) => reason,
            }
        }
        ForwardKind::Remote => remote(link, &shared, f).await,
    };
    shared.state(State::Failed { reason: failed });
}

/// Accept on every listener until the connection ends; returns why it stopped.
async fn serve(
    link: Link,
    listeners: Vec<TcpListener>,
    shared: &Arc<Shared>,
    f: Forward,
) -> String {
    let (tx, mut rx) = mpsc::unbounded_channel();
    // Dropped with this task: the listeners close, and every connection ends.
    let mut tasks = JoinSet::new();
    for l in listeners {
        let tx = tx.clone();
        tasks.spawn(async move {
            loop {
                match l.accept().await {
                    Ok(c) => {
                        if tx.send(c).is_err() {
                            return;
                        }
                    }
                    // Out of file handles and the like: wait rather than spin.
                    Err(_) => {
                        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                    }
                }
            }
        });
    }
    drop(tx);
    while let Some((tcp, peer)) = rx.recv().await {
        if link.0.is_closed() {
            return "the SSH connection ended".into();
        }
        let _ = tcp.set_nodelay(true);
        let (h, f, count) = (link.0.clone(), f.clone(), Counted::new(shared));
        tasks.spawn(async move {
            let _count = count;
            let _ = match f.kind {
                ForwardKind::Dynamic => socks(&h, tcp, peer).await,
                _ => direct(&h, tcp, peer, &f.target_host, f.target_port).await,
            };
        });
    }
    "stopped listening".into()
}

/// One connection of a local forward: a `direct-tcpip` channel to the target.
async fn direct(
    h: &Handle,
    mut tcp: TcpStream,
    peer: std::net::SocketAddr,
    host: &str,
    port: u16,
) -> io::Result<()> {
    let ch = h
        .channel_open_direct_tcpip(host, port.into(), peer.ip().to_string(), peer.port().into())
        .await
        .map_err(io::Error::other)?;
    let mut s = ch.into_stream();
    tokio::io::copy_bidirectional(&mut tcp, &mut s).await?;
    Ok(())
}

/// One connection of a dynamic forward: SOCKS5 CONNECT, the server making the connection
/// (so the name is looked up there, never here).
async fn socks(h: &Handle, mut tcp: TcpStream, peer: std::net::SocketAddr) -> io::Result<()> {
    let (addr, port) = tokio::time::timeout(net::TIMEOUT, accept_socks5(&mut tcp))
        .await
        .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))??;
    let ch = match h
        .channel_open_direct_tcpip(
            addr.to_string(),
            port.into(),
            peer.ip().to_string(),
            peer.port().into(),
        )
        .await
    {
        Ok(ch) => ch,
        Err(e) => {
            // 5: connection refused; the server could not reach it.
            reply_socks5(&mut tcp, 5).await?;
            return Err(io::Error::other(e));
        }
    };
    reply_socks5(&mut tcp, 0).await?;
    let mut s = ch.into_stream();
    tokio::io::copy_bidirectional(&mut tcp, &mut s).await?;
    Ok(())
}

/// Forgets a remote forward when its task ends, however it ends.
struct Asked {
    link: Link,
    key: (String, u32),
}

impl Drop for Asked {
    fn drop(&mut self) {
        self.link.1.lock().unwrap().remove(&self.key);
        let (h, (addr, port)) = (self.link.0.clone(), self.key.clone());
        RUNTIME.spawn(async move {
            let _ = h.cancel_tcpip_forward(addr, port).await;
        });
    }
}

async fn remote(link: Link, shared: &Arc<Shared>, f: Forward) -> String {
    // ADR 0017: loopback unless told; the server's GatewayPorts has the last word.
    let addr = if f.all_interfaces {
        "0.0.0.0"
    } else {
        "127.0.0.1"
    };
    let (tx, mut rx) = mpsc::unbounded_channel();
    let key = (addr.to_string(), u32::from(f.listen_port));
    // Before asking, so a connection arriving with the reply is already expected.
    link.1.lock().unwrap().insert(key.clone(), tx);
    let asked = Asked {
        link: link.clone(),
        key,
    };
    if link
        .0
        .tcpip_forward(addr, f.listen_port.into())
        .await
        .is_err()
    {
        // `asked` forgets it; cancelling what the server refused does no harm.
        return format!(
            "the server refused to listen on {addr}:{} (in use, or not allowed)",
            f.listen_port
        );
    }
    shared.state(State::Listening);
    let mut tasks = JoinSet::new();
    while let Some(ch) = rx.recv().await {
        let (f, count) = (f.clone(), Counted::new(shared));
        tasks.spawn(async move {
            let _count = count;
            let Ok(mut tcp) = net::dial(&Via::Direct, &f.target_host, f.target_port).await else {
                return; // dropping the channel closes it
            };
            let mut s = ch.into_stream();
            let _ = tokio::io::copy_bidirectional(&mut tcp, &mut s).await;
        });
    }
    drop(asked);
    "the SSH connection ended".into()
}
