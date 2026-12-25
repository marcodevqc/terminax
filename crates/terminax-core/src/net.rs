//! Proxy Routes (ADR 0013): every protocol reaches the network through [`dial`], so a route
//! covers a whole Session. Through a proxy the host name goes to the proxy as a name and is
//! never looked up here. SOCKS5 (RFC 1928, RFC 1929 logins) is in-house, and its address
//! parsing is shared with the dynamic port forward's server.

use std::future::Future;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use zeroize::Zeroizing;

use crate::ssh::Failure;

/// How long reaching a host (or its proxy, handshake included) may take.
pub const TIMEOUT: Duration = Duration::from_secs(15);

pub trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

/// A connection to the host: direct, through a SOCKS5 proxy, or a Tor stream.
pub type Stream = Box<dyn Io>;

/// Tor's bootstrap, as percent done and a phase in plain words.
pub type Progress = Arc<dyn Fn(u8, &str) + Send + Sync>;

pub type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// The built-in Tor client (ADR 0014), kept behind a trait so the core has none of arti's types.
pub trait Tor: Send + Sync {
    /// A stream to `host:port`, never sharing a circuit with another `isolation`. Bootstraps
    /// first if needed, reporting to `progress`. The error is for the user.
    fn connect(
        &self,
        host: String,
        port: u16,
        isolation: String,
        progress: Progress,
    ) -> BoxFuture<Result<Stream, String>>;
}

/// A Profile's route with what it needs to dial: the SOCKS5 password, the Tor client.
#[derive(Clone, Default)]
pub enum Via {
    #[default]
    Direct,
    Socks5 {
        host: String,
        port: u16,
        /// User name and password (RFC 1929); `None` offers no login.
        login: Option<(String, Zeroizing<String>)>,
    },
    Tor {
        client: Arc<dyn Tor>,
        /// The Profile id: Sessions of different Profiles never share a circuit.
        isolation: String,
        progress: Progress,
    },
    /// Through Jump Hosts already logged in to: for VNC and RDP (their own route carried the
    /// first hop).
    Ssh(Arc<crate::ssh::JumpChain>),
}

impl Via {
    /// "through Tor", "through socks.example.net:1080", or nothing for a direct connection.
    pub fn label(&self) -> Option<String> {
        match self {
            Via::Direct => None,
            Via::Socks5 { host, port, .. } => Some(format!("through {host}:{port}")),
            Via::Tor { .. } => Some("through Tor".into()),
            Via::Ssh(_) => Some("through a Jump Host".into()),
        }
    }
}

fn unreachable(reason: String) -> Failure {
    Failure::Unreachable { reason }
}

pub fn is_onion(host: &str) -> bool {
    host.trim_end_matches('.')
        .to_ascii_lowercase()
        .ends_with(".onion")
}

/// A TCP connection to `host:port`, the name looked up here. `what` names it in errors.
async fn tcp(host: &str, port: u16, what: &str) -> Result<TcpStream, Failure> {
    let work = async {
        let addrs: Vec<_> = tokio::net::lookup_host((host, port))
            .await
            .map_err(|_| unreachable(format!("{what} was not found; check the name")))?
            .collect();
        TcpStream::connect(&addrs[..])
            .await
            .map_err(|e| match e.kind() {
                io::ErrorKind::ConnectionRefused => {
                    unreachable(format!("{what} refused the connection"))
                }
                _ => unreachable(format!("{what}: {e}")),
            })
    };
    let s = tokio::time::timeout(TIMEOUT, work).await.map_err(|_| {
        unreachable(format!(
            "{what} did not answer within {} seconds",
            TIMEOUT.as_secs()
        ))
    })??;
    let _ = s.set_nodelay(true);
    Ok(s)
}

/// A TCP connection to `host:port` on a direct or SOCKS5 route, for the protocols that need a
/// socket (FTP's library). The built-in Tor client has no socket to give.
pub async fn dial_tcp(via: &Via, host: &str, port: u16) -> Result<TcpStream, Failure> {
    match via {
        Via::Direct if is_onion(host) => Err(unreachable(format!(
            "{host} is an onion address: it can only be reached through Tor"
        ))),
        Via::Direct => tcp(host, port, host).await,
        Via::Socks5 {
            host: ph,
            port: pp,
            login,
        } => {
            let proxy = format!("the SOCKS5 proxy {ph}:{pp}");
            let work = async {
                let mut s = tcp(ph, *pp, &proxy).await?;
                let login = login.as_ref().map(|(u, p)| (u.as_str(), p.as_str()));
                connect_socks5(&mut s, login, host, port)
                    .await
                    .map_err(|e| unreachable(format!("{proxy} {e}")))?;
                Ok(s)
            };
            tokio::time::timeout(TIMEOUT, work).await.map_err(|_| {
                unreachable(format!(
                    "{proxy} did not finish connecting within {} seconds",
                    TIMEOUT.as_secs()
                ))
            })?
        }
        Via::Tor { .. } => Err(unreachable(
            "FTP cannot use the built-in Tor client; choose \"My own Tor service\"".into(),
        )),
        Via::Ssh(_) => Err(unreachable("FTP cannot go through a Jump Host".into())),
    }
}

/// An FTP data connection to the port the server named. Direct, it goes to the control
/// connection's address `addr`; through a proxy, to `host` at that port, so the proxy (not this
/// machine) looks the name up again.
pub async fn dial_data(via: &Via, host: &str, addr: SocketAddr) -> io::Result<TcpStream> {
    let r = match via {
        Via::Direct => tokio::time::timeout(TIMEOUT, TcpStream::connect(addr))
            .await
            .unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into())),
        _ => dial_tcp(via, host, addr.port())
            .await
            .map_err(|f| io::Error::other(f.to_string())),
    };
    let s = r?;
    let _ = s.set_nodelay(true);
    Ok(s)
}

/// A stream to `host:port` on the route. The one way the core reaches the network. Boxed as
/// Send with a named lifetime, so callers nested in other generic futures (RDP's) stay Send.
pub fn dial<'a>(
    via: &'a Via,
    host: &'a str,
    port: u16,
) -> Pin<Box<dyn Future<Output = Result<Stream, Failure>> + Send + 'a>> {
    Box::pin(dial_inner(via, host, port))
}

async fn dial_inner(via: &Via, host: &str, port: u16) -> Result<Stream, Failure> {
    match via {
        Via::Tor {
            client,
            isolation,
            progress,
        } => client
            .connect(host.into(), port, isolation.clone(), progress.clone())
            .await
            .map_err(|e| unreachable(format!("Tor could not reach {host}:{port}: {e}"))),
        Via::Ssh(t) => t.open(host, port).await,
        _ => Ok(Box::new(dial_tcp(via, host, port).await?)),
    }
}

/// A SOCKS5 destination as it goes on the wire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Addr {
    Ip(IpAddr),
    Name(String),
}

impl Addr {
    /// A name stays a name: the proxy, not this machine, looks it up (ADR 0013).
    fn of(host: &str) -> Addr {
        let bare = host.trim_start_matches('[').trim_end_matches(']');
        bare.parse()
            .map_or_else(|_| Addr::Name(host.into()), Addr::Ip)
    }

    fn put(&self, out: &mut Vec<u8>) -> Result<(), String> {
        match self {
            Addr::Ip(IpAddr::V4(a)) => {
                out.push(1);
                out.extend(a.octets());
            }
            Addr::Ip(IpAddr::V6(a)) => {
                out.push(4);
                out.extend(a.octets());
            }
            Addr::Name(n) => {
                let len = u8::try_from(n.len())
                    .ok()
                    .filter(|&l| l > 0)
                    .ok_or("cannot be given a host name that long")?;
                out.push(3);
                out.push(len);
                out.extend(n.as_bytes());
            }
        }
        Ok(())
    }
}

impl std::fmt::Display for Addr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Addr::Ip(a) => a.fmt(f),
            Addr::Name(n) => n.fmt(f),
        }
    }
}

fn short(_: io::Error) -> String {
    "closed the connection in the middle of its reply".into()
}

/// The address type byte has been read; read the address and port after it.
pub(crate) async fn read_addr<S: AsyncRead + Unpin>(
    s: &mut S,
    atyp: u8,
) -> io::Result<(Addr, u16)> {
    let addr = match atyp {
        1 => {
            let mut b = [0u8; 4];
            s.read_exact(&mut b).await?;
            Addr::Ip(IpAddr::from(b))
        }
        4 => {
            let mut b = [0u8; 16];
            s.read_exact(&mut b).await?;
            Addr::Ip(IpAddr::from(b))
        }
        3 => {
            let len = s.read_u8().await? as usize;
            let mut b = vec![0u8; len];
            s.read_exact(&mut b).await?;
            let name = String::from_utf8(b)
                .ok()
                .filter(|n| !n.is_empty() && !n.chars().any(|c| c.is_control()))
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "bad host name"))?;
            Addr::Name(name)
        }
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unknown address type",
            ));
        }
    };
    Ok((addr, s.read_u16().await?))
}

fn reply_meaning(code: u8) -> &'static str {
    match code {
        1 => "general failure",
        2 => "not allowed by its rules",
        3 => "network unreachable",
        4 => "host unreachable",
        5 => "connection refused",
        6 => "timed out",
        7 => "command not supported",
        8 => "address type not supported",
        _ => "unknown reason",
    }
}

/// The client half of a SOCKS5 handshake, CONNECT to `host:port`. The error finishes the
/// sentence "the SOCKS5 proxy … ".
pub(crate) async fn connect_socks5<S: AsyncRead + AsyncWrite + Unpin>(
    s: &mut S,
    login: Option<(&str, &str)>,
    host: &str,
    port: u16,
) -> Result<(), String> {
    let methods: &[u8] = if login.is_some() { &[0, 2] } else { &[0] };
    let mut hello = vec![5, methods.len() as u8];
    hello.extend(methods);
    s.write_all(&hello).await.map_err(short)?;
    let mut pick = [0u8; 2];
    s.read_exact(&mut pick).await.map_err(short)?;
    if pick[0] != 5 {
        return Err(format!(
            "is not a SOCKS5 proxy (it answered version {})",
            pick[0]
        ));
    }
    match (pick[1], login) {
        (0, _) => {}
        (2, Some((user, pass))) => {
            let (u, p) = (user.as_bytes(), pass.as_bytes());
            let (Ok(ul), Ok(pl)) = (u8::try_from(u.len()), u8::try_from(p.len())) else {
                return Err("cannot take a user name or password that long".into());
            };
            let mut msg = Zeroizing::new(Vec::with_capacity(3 + u.len() + p.len()));
            msg.push(1);
            msg.push(ul);
            msg.extend(u);
            msg.push(pl);
            msg.extend(p);
            s.write_all(&msg).await.map_err(short)?;
            let mut ok = [0u8; 2];
            s.read_exact(&mut ok).await.map_err(short)?;
            if ok[0] != 1 {
                return Err(format!(
                    "sent a login reply of an unknown version ({})",
                    ok[0]
                ));
            }
            if ok[1] != 0 {
                return Err("refused the user name or password".into());
            }
        }
        (2, None) => return Err("asks for a user name and password".into()),
        (0xff, _) => return Err("accepts none of the login methods offered".into()),
        (m, _) => return Err(format!("chose a login method that was not offered ({m})")),
    }
    let mut req = vec![5, 1, 0];
    Addr::of(host).put(&mut req)?;
    req.extend(port.to_be_bytes());
    s.write_all(&req).await.map_err(short)?;
    let mut head = [0u8; 4];
    s.read_exact(&mut head).await.map_err(short)?;
    if head[0] != 5 {
        return Err(format!(
            "sent a reply that is not SOCKS5 (version {})",
            head[0]
        ));
    }
    if head[1] != 0 {
        return Err(format!(
            "refused the connection to {host}:{port}: {}",
            reply_meaning(head[1])
        ));
    }
    if head[2] != 0 {
        return Err("sent a malformed reply".into());
    }
    read_addr(s, head[3])
        .await
        .map_err(|_| "sent a malformed reply".to_string())?;
    Ok(())
}

/// The server half for a dynamic port forward: no login, CONNECT only. Returns where the client
/// wants to go, or answers the client with an error and fails.
pub(crate) async fn accept_socks5<S: AsyncRead + AsyncWrite + Unpin>(
    s: &mut S,
) -> io::Result<(Addr, u16)> {
    let bad = |m: &str| io::Error::new(io::ErrorKind::InvalidData, m.to_string());
    let mut head = [0u8; 2];
    s.read_exact(&mut head).await?;
    if head[0] != 5 {
        return Err(bad("not SOCKS5"));
    }
    let mut methods = vec![0u8; head[1] as usize];
    s.read_exact(&mut methods).await?;
    if !methods.contains(&0) {
        s.write_all(&[5, 0xff]).await?;
        return Err(bad("the client wants a login"));
    }
    s.write_all(&[5, 0]).await?;
    let mut req = [0u8; 4];
    s.read_exact(&mut req).await?;
    if req[0] != 5 || req[2] != 0 {
        return Err(bad("malformed request"));
    }
    if req[1] != 1 {
        reply_socks5(s, 7).await?;
        return Err(bad("only CONNECT is supported"));
    }
    match read_addr(s, req[3]).await {
        Ok(t) => Ok(t),
        Err(e) => {
            let _ = reply_socks5(s, 8).await;
            Err(e)
        }
    }
}

/// Answer a SOCKS5 request: `0` for success, else a reply code. The bound address is not known
/// (the server makes the connection), so it is all zeros.
pub(crate) async fn reply_socks5<S: AsyncWrite + Unpin>(s: &mut S, code: u8) -> io::Result<()> {
    s.write_all(&[5, code, 0, 1, 0, 0, 0, 0, 0, 0]).await
}

#[cfg(test)]
mod tests;
