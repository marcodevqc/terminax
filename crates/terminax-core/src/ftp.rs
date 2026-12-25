//! FTP and FTPS File Sessions (ADR 0010) behind the same [`FileSession`] trait as SFTP.
//!
//! FTP runs one transfer per control connection, so a Session keeps a small pool: browsing
//! borrows one for each command, and each open file holds one until it is closed. Names travel
//! as bytes (a Latin-1 mapping is byte-for-byte). Only passive mode is used: `EPSV`, which names
//! no address, or `PASV` for servers that refuse it, whose address is replaced by the control
//! connection's (no FTP bounce).

mod list;

use std::io;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use suppaftp::tokio::{AsyncRustlsConnector, AsyncRustlsFtpStream, AsyncRustlsStream};
use suppaftp::types::FileType;
use suppaftp::{FtpError, Mode, Status};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::Notify;
use zeroize::Zeroizing;

use crate::net::{self, Via};
use crate::sftp::{Entry, FileSession, FsError, FsResult, Kind, MAX_CHUNK, Reason, basename, join};
use crate::ssh::{Failure, TLS_PREFIX};

type Raw = AsyncRustlsFtpStream;

/// A logged-in control connection and, over TLS, its session store.
struct Ftp {
    raw: Raw,
    tickets: Option<Arc<Tickets>>,
}

impl std::ops::Deref for Ftp {
    type Target = Raw;
    fn deref(&self) -> &Raw {
        &self.raw
    }
}

impl std::ops::DerefMut for Ftp {
    fn deref_mut(&mut self) -> &mut Raw {
        &mut self.raw
    }
}

impl Ftp {
    /// Out of TLS 1.3 tickets: the next data connection could not resume this control
    /// connection's session, which servers like ProFTPD refuse. rustls spends a ticket per
    /// resumption, and a data connection dropped early never reads its replacement.
    fn spent(&self) -> bool {
        self.tickets.as_ref().is_some_and(|t| {
            t.issued.load(Ordering::Relaxed) && t.held.load(Ordering::Relaxed) == 0
        })
    }
}

/// rustls' ticket cache, counted. TLS 1.2 sessions are reusable and never counted.
#[derive(Debug)]
struct Tickets {
    inner: rustls::client::ClientSessionMemoryCache,
    issued: AtomicBool,
    held: AtomicUsize,
}

/// rustls keeps at most this many TLS 1.3 tickets per server.
const MAX_TICKETS: usize = 8;

impl rustls::client::ClientSessionStore for Tickets {
    fn set_kx_hint(&self, name: ServerName<'static>, group: rustls::NamedGroup) {
        self.inner.set_kx_hint(name, group)
    }
    fn kx_hint(&self, name: &ServerName<'_>) -> Option<rustls::NamedGroup> {
        self.inner.kx_hint(name)
    }
    fn set_tls12_session(
        &self,
        name: ServerName<'static>,
        v: rustls::client::Tls12ClientSessionValue,
    ) {
        self.inner.set_tls12_session(name, v)
    }
    fn tls12_session(
        &self,
        name: &ServerName<'_>,
    ) -> Option<rustls::client::Tls12ClientSessionValue> {
        self.inner.tls12_session(name)
    }
    fn remove_tls12_session(&self, name: &ServerName<'static>) {
        self.inner.remove_tls12_session(name)
    }
    fn insert_tls13_ticket(
        &self,
        name: ServerName<'static>,
        v: rustls::client::Tls13ClientSessionValue,
    ) {
        self.issued.store(true, Ordering::Relaxed);
        let _ = self
            .held
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                Some((n + 1).min(MAX_TICKETS))
            });
        self.inner.insert_tls13_ticket(name, v)
    }
    fn take_tls13_ticket(
        &self,
        name: &ServerName<'static>,
    ) -> Option<rustls::client::Tls13ClientSessionValue> {
        let t = self.inner.take_tls13_ticket(name);
        if t.is_some() {
            let _ = self
                .held
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                    Some(n.saturating_sub(1))
                });
        }
        t
    }
}
type Stream = suppaftp::tokio::TransferStream<AsyncRustlsStream>;

const TIMEOUT: Duration = Duration::from_secs(15);
/// Idle connections kept for the next command; more are closed.
const KEEP_IDLE: usize = 4;
/// An idle connection older than this is checked with `NOOP` before it is used.
const STALE: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Security {
    /// Plain FTP: everything, the password included, in the clear.
    None,
    /// `AUTH TLS` on the usual port, then `PROT P` for data.
    Explicit,
    /// TLS from the first byte (port 990).
    Implicit,
}

/// Where and how to log in. `known` is the stored certificate of a trusted FTPS server, as
/// [`TLS_PREFIX`] and its SHA-256 in hex.
pub struct Target {
    pub host: String,
    pub port: u16,
    pub security: Security,
    /// `None` logs in as `anonymous`.
    pub user: Option<String>,
    pub password: Zeroizing<String>,
    pub known: Option<String>,
    /// The Proxy Route, for the control and every data connection.
    pub via: Via,
}

#[derive(Debug, Default, Clone, Copy)]
struct Feats {
    mlst: bool,
    mfmt: bool,
}

struct Cfg {
    /// Its `password` is moved to [`Cfg::password`] on connect.
    target: Target,
    tls: Option<Arc<Pinned>>,
    /// For new pool connections; `None` once the Vault is locked, so no more can be made.
    password: Mutex<Option<Zeroizing<String>>>,
    /// What the server answered to `EPSV` once: 0 not asked yet, 1 yes, 2 no (use `PASV`).
    epsv: AtomicU8,
    /// Whether `SITE CHMOD` works, from `SITE HELP` once: 0 unknown, 1 yes, 2 no.
    chmod: AtomicU8,
}

pub struct FtpSession {
    cfg: Arc<Cfg>,
    feats: Feats,
    idle: Mutex<Vec<(Instant, Ftp)>>,
}

impl FtpSession {
    /// `Some(false)` when the server said it does not let us change permissions: the File
    /// Panel shows the reason before anyone tries. `None` when it did not say.
    pub fn can_chmod(&self) -> Option<bool> {
        match self.cfg.chmod.load(Ordering::Relaxed) {
            1 => Some(true),
            2 => Some(false),
            _ => None,
        }
    }
}

/// A file opened for reading or writing; holds its own control connection.
pub struct FtpFile {
    path: Vec<u8>,
    write: Option<bool>,
    st: tokio::sync::Mutex<Open>,
    turn: Notify,
}

struct Open {
    ftp: Option<Ftp>,
    stream: Option<Stream>,
    /// Where the data stream stands; reads and writes wait for their turn at this offset.
    pos: u64,
    eof: bool,
    broken: Option<FsError>,
}

/// Trusts exactly the certificate the user trusted, like an SSH host key (ADR 0010). The
/// handshake signature is still checked, so the certificate alone proves nothing.
#[derive(Debug)]
pub(crate) struct Pinned {
    known: Option<String>,
    seen: Mutex<Option<String>>,
    provider: Arc<CryptoProvider>,
}

impl Pinned {
    pub(crate) fn new(known: Option<String>) -> Arc<Self> {
        // The ring provider has no post-quantum key exchange; FTPS and RDP servers do not offer one either.
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        Arc::new(Self {
            known,
            seen: Mutex::new(None),
            provider,
        })
    }

    /// A client config that trusts only this certificate.
    pub(crate) fn config(self: &Arc<Self>) -> rustls::ClientConfig {
        rustls::ClientConfig::builder_with_provider(self.provider.clone())
            .with_safe_default_protocol_versions()
            .expect("ring supports the default versions")
            .dangerous()
            .with_custom_certificate_verifier(self.clone())
            .with_no_client_auth()
    }

    /// Why the handshake failed, when it was the certificate: not trusted yet, or changed.
    pub(crate) fn failure(&self, host: &str, port: u16) -> Option<Failure> {
        let seen = self.seen.lock().unwrap().clone()?;
        match &self.known {
            None => Some(Failure::UnknownHost {
                host: host.into(),
                port,
                key_type: "TLS certificate".into(),
                fingerprint: shown(&seen[TLS_PREFIX.len()..]),
                key: seen,
            }),
            Some(known) if &seen != known => Some(Failure::ChangedHost {
                host: host.into(),
                port,
                key_type: "TLS certificate".into(),
                fingerprint: shown(&seen[TLS_PREFIX.len()..]),
                known_fingerprint: shown(known.strip_prefix(TLS_PREFIX).unwrap_or(known)),
            }),
            Some(_) => None,
        }
    }
}

fn sha256_hex(der: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, der)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// `AB:CD:...`, the way certificate fingerprints are usually shown.
fn shown(hex: &str) -> String {
    hex.as_bytes()
        .chunks(2)
        .map(|c| String::from_utf8_lossy(c).to_uppercase())
        .collect::<Vec<_>>()
        .join(":")
}

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let fp = format!("{TLS_PREFIX}{}", sha256_hex(end_entity));
        let ok = self.known.as_deref() == Some(fp.as_str());
        *self.seen.lock().unwrap() = Some(fp);
        if ok {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General("certificate not trusted".into()))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// Bytes on the wire, one char per byte.
#[derive(Debug)]
struct Latin1;

impl suppaftp::Encoding for Latin1 {
    fn decode(&self, bytes: &[u8]) -> String {
        bytes.iter().map(|&b| char::from(b)).collect()
    }
    fn encode(&self, text: &str) -> io::Result<Vec<u8>> {
        Ok(bytes(text))
    }
}

/// A path as an FTP command argument. A line break would end the command and start another
/// the server runs as ours, so a name holding one (typed, or from a hostile listing) is refused.
fn arg(path: &[u8]) -> FsResult<String> {
    if path.iter().any(|c| matches!(c, b'\r' | b'\n' | 0)) {
        return Err(FsError::new(
            path,
            Reason::Other("FTP cannot use a name with a line break in it".into()),
        ));
    }
    Ok(Latin1.decode(path))
}

fn bytes(s: &str) -> Vec<u8> {
    // Only ever called on strings made by `arg` or the Latin-1 decoder: every char fits a byte.
    s.chars()
        .map(|c| u8::try_from(u32::from(c)).unwrap_or(b'?'))
        .collect()
}

use suppaftp::Encoding as _;

fn clean(b: &[u8]) -> String {
    let s = String::from_utf8_lossy(b);
    let s = s.trim();
    let s = s
        .get(4..)
        .filter(|_| {
            s.as_bytes()
                .get(3)
                .is_some_and(|c| *c == b' ' || *c == b'-')
        })
        .unwrap_or(s);
    s.chars().filter(|c| !c.is_control()).collect()
}

fn fail(path: &[u8], e: FtpError) -> FsError {
    fail_as(path, e, true)
}

/// A bare `550` says nothing more than "no": for a lookup or a delete that means the name is
/// not there (`missing`), for anything else the server's own words are all we have.
fn fail_as(path: &[u8], e: FtpError, missing: bool) -> FsError {
    let reason = match e {
        FtpError::UnexpectedResponse(r) => {
            let msg = clean(&r.body);
            let lower = msg.to_lowercase();
            match r.status.code() {
                421 => Reason::ConnectionLost,
                530 | 532 | 553 => Reason::PermissionDenied,
                550 if ["permission", "denied", "access"]
                    .iter()
                    .any(|w| lower.contains(w)) =>
                {
                    Reason::PermissionDenied
                }
                550 if lower.contains("exist") && !lower.contains("not") => Reason::Exists,
                550 if missing
                    || ["no such", "not found", "not exist"]
                        .iter()
                        .any(|w| lower.contains(w)) =>
                {
                    Reason::NotFound
                }
                _ => Reason::Other(msg),
            }
        }
        FtpError::DataConnectionAlreadyOpen => {
            Reason::Other("a transfer is already running".into())
        }
        _ => Reason::ConnectionLost,
    };
    FsError::new(path, reason)
}

fn lost(path: &[u8]) -> FsError {
    FsError::new(path, Reason::ConnectionLost)
}

fn now() -> u32 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as u32)
}

/// Data connections, with a timeout, on the Session's route (ADR 0013).
fn passive(
    via: Via,
    host: String,
    addr: SocketAddr,
) -> std::pin::Pin<
    Box<dyn std::future::Future<Output = suppaftp::FtpResult<TcpStream>> + Send + Sync>,
> {
    Box::pin(async move {
        net::dial_data(&via, &host, addr)
            .await
            .map_err(FtpError::ConnectionError)
    })
}

/// One logged-in control connection; the error is for the user.
async fn dial(cfg: &Cfg) -> Result<(Ftp, Feats), Failure> {
    let t = &cfg.target;
    let secret = cfg
        .password
        .lock()
        .unwrap()
        .clone()
        .ok_or_else(|| Failure::Unreachable {
            reason: "the Vault was locked: log in again".into(),
        })?;
    let net = |e: io::Error| match e.kind() {
        io::ErrorKind::ConnectionRefused => Failure::Unreachable {
            reason: format!("{} refused the connection", t.host),
        },
        _ => Failure::Unreachable {
            reason: e.to_string(),
        },
    };
    let tls_fail = |e: FtpError| match &cfg.tls {
        Some(pin) => pin
            .failure(&t.host, t.port)
            .unwrap_or_else(|| Failure::Unreachable {
                reason: format!("the secure connection failed: {e}"),
            }),
        None => Failure::Unreachable {
            reason: e.to_string(),
        },
    };
    let other = |e: FtpError| match e {
        FtpError::ConnectionError(e) => net(e),
        FtpError::UnexpectedResponse(r) => Failure::Other {
            reason: clean(&r.body),
        },
        e => Failure::Other {
            reason: e.to_string(),
        },
    };
    let stream = net::dial_tcp(&t.via, &t.host, t.port).await?;
    // A config per control connection, shared with its data connections: servers want each
    // data connection to resume its own control connection's TLS session, not another's.
    let tickets = cfg.tls.as_ref().map(|_| {
        Arc::new(Tickets {
            inner: rustls::client::ClientSessionMemoryCache::new(4),
            issued: AtomicBool::new(false),
            held: AtomicUsize::new(0),
        })
    });
    let connector = || {
        let pin = cfg.tls.clone().expect("FTPS has a verifier");
        let mut config = pin.config();
        config.resumption =
            rustls::client::Resumption::store(tickets.clone().expect("FTPS has a store"));
        AsyncRustlsConnector::from(tokio_rustls::TlsConnector::from(Arc::new(config)))
    };
    let ftp = match t.security {
        Security::None => Raw::connect_with_stream(stream).await.map_err(other)?,
        Security::Explicit => Raw::connect_with_stream(stream)
            .await
            .map_err(other)?
            .into_secure(connector(), &t.host)
            .await
            .map_err(tls_fail)?,
        Security::Implicit => {
            let mut f = Raw::connect_secure_implicit_with_stream(stream, connector(), &t.host)
                .await
                .map_err(tls_fail)?;
            for c in ["PBSZ 0", "PROT P"] {
                f.custom_command(c, &[Status::CommandOk])
                    .await
                    .map_err(other)?;
            }
            f
        }
    };
    let (via, host) = (t.via.clone(), t.host.clone());
    let mut ftp = ftp.passive_stream_builder(move |addr| passive(via.clone(), host.clone(), addr));
    let user = t.user.as_deref().unwrap_or("anonymous");
    let pass: &str = if t.user.is_some() {
        &secret
    } else {
        "anonymous@"
    };
    ftp.login(user, pass).await.map_err(|e| match e {
        FtpError::UnexpectedResponse(r) => Failure::AuthFailed {
            detail: clean(&r.body),
        },
        e => other(e),
    })?;
    // EPSV names only a port, so the data connection always goes to the control connection's
    // address (no FTP bounce possible); servers that refuse it get PASV, whose address the
    // workaround swaps for the control connection's. Asked once per Session.
    let epsv = match cfg.epsv.load(Ordering::Relaxed) {
        1 => true,
        2 => false,
        _ => match ftp
            .custom_command("EPSV", &[Status::ExtendedPassiveMode])
            .await
        {
            Ok(_) => {
                cfg.epsv.store(1, Ordering::Relaxed);
                true
            }
            // A refusal is an answer; a dropped connection is not, and fails the next command.
            Err(FtpError::UnexpectedResponse(_)) => {
                cfg.epsv.store(2, Ordering::Relaxed);
                false
            }
            Err(e) => return Err(other(e)),
        },
    };
    if cfg.chmod.load(Ordering::Relaxed) == 0 {
        let answer = match ftp.custom_command("SITE HELP", &[Status::Help]).await {
            Ok(r) => chmod_listed(&r.body),
            Err(e) => site_refused(&e),
        };
        cfg.chmod.store(
            answer.map_or(0, |ok| if ok { 1 } else { 2 }),
            Ordering::Relaxed,
        );
    }
    if epsv {
        ftp.set_mode(Mode::ExtendedPassive);
    } else {
        ftp.set_mode(Mode::Passive);
        ftp.set_passive_nat_workaround(true);
    }
    let feats = ftp.feat().await.unwrap_or_default();
    let has = |k: &str| feats.keys().any(|f| f.eq_ignore_ascii_case(k));
    if has("UTF8") {
        let _ = ftp.opts("UTF8", Some("ON")).await;
    }
    ftp.set_encoding(Latin1).await;
    ftp.transfer_type(FileType::Binary).await.map_err(other)?;
    Ok((
        Ftp { raw: ftp, tickets },
        Feats {
            mlst: has("MLST"),
            mfmt: has("MFMT"),
        },
    ))
}

/// Shown on the File Panel's Permissions item for a server without `SITE CHMOD`.
pub const NO_CHMOD: &str = "This server does not let Terminax change permissions";

/// Whether a `SITE HELP` reply lists `CHMOD` as working. vsftpd answers `214 CHMOD UMASK HELP`
/// (no `CHMOD` once `chmod_enable=NO`); ProFTPD lists one command per line and marks the
/// unimplemented ones with `*`.
fn chmod_listed(body: &[u8]) -> Option<bool> {
    let text = String::from_utf8_lossy(body).to_ascii_uppercase();
    Some(
        text.split(|c: char| c.is_whitespace() || c == '-')
            .any(|w| w == "CHMOD"),
    )
}

/// A refused `SITE HELP`: permission denied (vsftpd refuses all `SITE` commands to anonymous
/// users) means no `SITE CHMOD` either; anything else (not implemented) tells us nothing.
fn site_refused(e: &FtpError) -> Option<bool> {
    match e {
        FtpError::UnexpectedResponse(r) if matches!(r.status.code(), 530 | 550) => Some(false),
        _ => None,
    }
}

/// Log in; trust problems come back as [`Failure::UnknownHost`] or [`Failure::ChangedHost`]
/// with the certificate's fingerprint, as for SSH.
pub async fn connect(mut target: Target) -> Result<FtpSession, Failure> {
    let password = std::mem::take(&mut target.password);
    let tls = (target.security != Security::None).then(|| Pinned::new(target.known.clone()));
    let cfg = Arc::new(Cfg {
        target,
        tls,
        password: Mutex::new(Some(password)),
        epsv: AtomicU8::new(0),
        chmod: AtomicU8::new(0),
    });
    let (ftp, feats) = tokio::time::timeout(TIMEOUT * 2, dial(&cfg))
        .await
        .map_err(|_| Failure::Unreachable {
            reason: format!(
                "{} did not finish logging in within 30 seconds",
                cfg.target.host
            ),
        })??;
    Ok(FtpSession {
        cfg,
        feats,
        idle: Mutex::new(vec![(Instant::now(), ftp)]),
    })
}

impl FtpSession {
    /// Wipe the password (the Vault was locked, or the Tab closed): connections already open
    /// carry on, new ones fail as a lost connection until the user logs in again.
    pub fn forget_password(&self) {
        self.cfg.password.lock().unwrap().take();
    }

    /// A connection for one command; give it back with [`Self::put`] once it is clean.
    async fn take(&self, path: &[u8]) -> FsResult<Ftp> {
        loop {
            let next = self.idle.lock().unwrap().pop();
            match next {
                Some((_, f)) if f.spent() => quit(vec![f]),
                Some((at, mut f)) if at.elapsed() > STALE => {
                    if f.noop().await.is_ok() {
                        return Ok(f);
                    }
                }
                Some((_, f)) => return Ok(f),
                None => break,
            }
        }
        let (f, _) = tokio::time::timeout(TIMEOUT * 2, dial(&self.cfg))
            .await
            .map_err(|_| lost(path))?
            .map_err(|_| lost(path))?;
        Ok(f)
    }

    fn put(&self, f: Ftp) {
        let mut idle = self.idle.lock().unwrap();
        if idle.len() < KEEP_IDLE {
            idle.push((Instant::now(), f));
        } else {
            quit(vec![f]);
        }
    }

    /// Run one command; the connection goes back unless it was lost (or the command cancelled).
    async fn run<T>(
        &self,
        path: &[u8],
        op: impl AsyncFnOnce(&mut Ftp) -> suppaftp::FtpResult<T>,
    ) -> FsResult<T> {
        self.run_as(path, true, op).await
    }

    /// [`Self::run`] for a command whose bare refusal does not mean "not there" (see [`fail_as`]).
    async fn run_as<T>(
        &self,
        path: &[u8],
        missing: bool,
        op: impl AsyncFnOnce(&mut Ftp) -> suppaftp::FtpResult<T>,
    ) -> FsResult<T> {
        let mut f = self.take(path).await?;
        match op(&mut f).await {
            Ok(v) => {
                self.put(f);
                Ok(v)
            }
            Err(e) => {
                let e = fail_as(path, e, missing);
                if e.reason != Reason::ConnectionLost {
                    self.put(f);
                }
                Err(e)
            }
        }
    }

    /// What `path` is, following links: MLST, or SIZE for files and CWD for folders.
    async fn stat_followed(&self, path: &[u8], name: Vec<u8>) -> FsResult<Entry> {
        let p = arg(path)?;
        if self.feats.mlst {
            let line = self.run(path, async |f| f.mlst(Some(&p)).await).await?;
            let mut e = list::mlsd(bytes(line.trim_start()).as_slice()).ok_or_else(|| {
                FsError::new(
                    path,
                    Reason::Other("the server's answer was not understood".into()),
                )
            })?;
            e.name = name;
            return Ok(e);
        }
        // Following links: SIZE answers for files, CWD for folders.
        self.run(path, async |f| match f.size(&p).await {
            Ok(size) => {
                let modified = f
                    .custom_command(format!("MDTM {p}"), &[Status::File])
                    .await
                    .ok()
                    .and_then(|r| list::stamp(clean(&r.body).as_bytes()));
                Ok(Entry {
                    name: name.clone(),
                    kind: Kind::File,
                    size: size as u64,
                    modified,
                    mode: None,
                    target: None,
                })
            }
            Err(FtpError::UnexpectedResponse(size)) => match f.cwd(&p).await {
                Ok(()) => Ok(Entry {
                    name: name.clone(),
                    kind: Kind::Dir,
                    size: 0,
                    modified: None,
                    mode: None,
                    target: None,
                }),
                // CWD's bare 550 only says "not a folder"; if SIZE said more (denied,
                // unsupported), that is the answer, never "not found".
                Err(FtpError::UnexpectedResponse(cwd)) => {
                    let missing = fail(b"", FtpError::UnexpectedResponse(size.clone())).reason
                        == Reason::NotFound;
                    Err(FtpError::UnexpectedResponse(if missing {
                        cwd
                    } else {
                        size
                    }))
                }
                Err(e) => Err(e),
            },
            Err(e) => Err(e),
        })
        .await
    }

    async fn exists(&self, path: &[u8]) -> FsResult<bool> {
        match self.stat(path, false).await {
            Ok(_) => Ok(true),
            Err(e) if e.reason == Reason::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }
}

/// Say goodbye instead of hanging up, so the server ends the session (and its TLS) cleanly.
fn quit(conns: Vec<Ftp>) {
    if conns.is_empty() {
        return;
    }
    crate::ssh::runtime().spawn(async move {
        for mut f in conns {
            let _ = tokio::time::timeout(Duration::from_secs(2), f.quit()).await;
        }
    });
}

impl Drop for FtpSession {
    fn drop(&mut self) {
        quit(
            std::mem::take(&mut *self.idle.lock().unwrap())
                .into_iter()
                .map(|(_, f)| f)
                .collect(),
        );
    }
}

/// `/a/./b/../c` as `/a/c`.
fn normalize(p: &[u8]) -> Vec<u8> {
    let mut parts: Vec<&[u8]> = Vec::new();
    for s in p.split(|&c| c == b'/') {
        match s {
            b"" | b"." => {}
            b".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    let mut out = Vec::new();
    for s in parts {
        out.push(b'/');
        out.extend_from_slice(s);
    }
    if out.is_empty() {
        out.push(b'/');
    }
    out
}

fn mfmt_time(t: u32) -> String {
    let (d, s) = (t / 86_400, t % 86_400);
    // Inverse of days_from_civil.
    let z = d as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}{month:02}{day:02}{:02}{:02}{:02}",
        s / 3600,
        s % 3600 / 60,
        s % 60
    )
}

impl FileSession for FtpSession {
    type File = FtpFile;

    async fn list(&self, dir: &[u8], batch: &mut (dyn FnMut(Vec<Entry>) + Send)) -> FsResult<()> {
        let d = arg(dir)?;
        let entries = if self.feats.mlst {
            let lines = self.run(dir, async |f| f.mlsd(Some(&d)).await).await?;
            list::parse_mlsd(&lines.iter().map(|l| bytes(l)).collect::<Vec<_>>())
        } else {
            // `-a` shows dot files on servers that hide them; servers that do not know it refuse.
            let lines = self
                .run(dir, async |f| {
                    f.cwd(&d).await?;
                    match f.list(Some("-a")).await {
                        Ok(l) => Ok(l),
                        Err(FtpError::UnexpectedResponse(_)) => f.list(None).await,
                        Err(e) => Err(e),
                    }
                })
                .await?;
            list::parse_list(&lines.iter().map(|l| bytes(l)).collect::<Vec<_>>(), now())
        };
        for chunk in entries.chunks(1000) {
            batch(chunk.to_vec());
        }
        Ok(())
    }

    async fn stat(&self, path: &[u8], follow: bool) -> FsResult<Entry> {
        let name = basename(path).to_vec();
        if normalize(path) == b"/" {
            return Ok(Entry {
                name: b"/".to_vec(),
                kind: Kind::Dir,
                size: 0,
                modified: None,
                mode: None,
                target: None,
            });
        }
        if !follow {
            // MLST, SIZE and CWD all follow links; only the parent's listing shows a link as one,
            // so a link to a folder is never taken for the folder (remove_tree relies on this).
            // shortcut: one listing per call, so a folder upload lists its target once per file;
            // cache listings if that gets slow.
            let full = normalize(path);
            let cut = full.iter().rposition(|&c| c == b'/').unwrap_or(0);
            let parent = if cut == 0 {
                b"/".to_vec()
            } else {
                full[..cut].to_vec()
            };
            let mut found = None;
            let listed = self
                .list(&parent, &mut |b| {
                    if found.is_none() {
                        found = b.into_iter().find(|e| e.name == name);
                    }
                })
                .await;
            // A parent we may not list (write-only upload folders) says nothing about the name:
            // ask about it directly, and never call it missing on that probe alone.
            let unlisted = match listed {
                Ok(()) if found.is_some() => return Ok(found.unwrap()),
                Err(e) if e.reason == Reason::ConnectionLost => return Err(e),
                Err(e) => Some(e),
                Ok(()) => None,
            };
            // Not listed (a server hiding dot files): a file if it has a size; anything else
            // is reported as Other, which is neither followed nor recursed into.
            return match self.stat_followed(path, name).await {
                Ok(e) if e.kind == Kind::File => Ok(e),
                Ok(e) => Ok(Entry {
                    kind: Kind::Other,
                    ..e
                }),
                Err(e) if e.reason == Reason::NotFound => Err(unlisted.unwrap_or(e)),
                Err(e) => Err(e),
            };
        }
        self.stat_followed(path, name).await
    }

    async fn realpath(&self, path: &[u8]) -> FsResult<Vec<u8>> {
        if path.starts_with(b"/") {
            return Ok(normalize(path));
        }
        let cwd = self.run(path, async |f| f.pwd().await).await?;
        Ok(normalize(&join(&bytes(&cwd), path)))
    }

    async fn open_read(&self, path: &[u8]) -> FsResult<FtpFile> {
        Ok(FtpFile::new(path, None, self.take(path).await?, 0))
    }

    async fn open_write(&self, path: &[u8], fresh: bool) -> FsResult<FtpFile> {
        // FTP has no exclusive create: check, then STOR on the first write.
        // shortcut: a name that appears between the check and the STOR is overwritten; FTP offers nothing better.
        let size = if fresh {
            if self.exists(path).await? {
                return Err(FsError::new(path, Reason::Exists));
            }
            0
        } else {
            let p = arg(path)?;
            self.run(path, async |f| f.size(&p).await).await? as u64
        };
        Ok(FtpFile::new(
            path,
            Some(fresh),
            self.take(path).await?,
            size,
        ))
    }

    async fn read(&self, file: &FtpFile, offset: u64, len: u32) -> FsResult<Vec<u8>> {
        let mut st = file.wait(offset).await?;
        if st.eof && offset >= st.pos {
            return Ok(Vec::new());
        }
        let r = async {
            if st.stream.is_none() || offset != st.pos {
                // A read from elsewhere: start the download again from there.
                if let Some(s) = st.stream.take() {
                    drop(s);
                }
                let ftp = st.ftp.as_mut().ok_or_else(|| lost(&file.path))?;
                let p = arg(&file.path)?;
                ftp.resume_transfer(offset as usize)
                    .await
                    .map_err(|e| fail(&file.path, e))?;
                st.stream = Some(
                    ftp.retr_as_stream(&p)
                        .await
                        .map_err(|e| fail(&file.path, e))?,
                );
                st.pos = offset;
                st.eof = false;
            }
            let s = st.stream.as_mut().unwrap();
            let mut buf = vec![0; len as usize];
            let mut n = 0;
            while n < buf.len() {
                match s.read(&mut buf[n..]).await.map_err(|_| lost(&file.path))? {
                    0 => break,
                    k => n += k,
                }
            }
            buf.truncate(n);
            Ok(buf)
        }
        .await;
        file.advance(&mut st, r)
    }

    async fn write(&self, file: &FtpFile, offset: u64, mut data: Vec<u8>) -> FsResult<()> {
        let mut st = file.wait(offset).await?;
        let r = async {
            if offset > st.pos {
                return Err(FsError::new(
                    &file.path,
                    Reason::Other("FTP can only append to the end of a file".into()),
                ));
            }
            // After a pause the server may hold bytes the engine did not count yet. They came
            // from this same unchanged file (the engine checks), and FTP cannot overwrite: skip them.
            data.drain(..((st.pos - offset) as usize).min(data.len()));
            if data.is_empty() {
                return Ok(data);
            }
            if st.stream.is_none() {
                let p = arg(&file.path)?;
                let ftp = st.ftp.as_mut().ok_or_else(|| lost(&file.path))?;
                st.stream = Some(if file.write == Some(true) {
                    ftp.put_with_stream(&p)
                        .await
                        .map_err(|e| fail(&file.path, e))?
                } else {
                    // A refused APPE (a ProFTPD `<Limit APPE>`, servers without it): the
                    // Transfer Queue starts the upload over with STOR.
                    ftp.append_with_stream(&p).await.map_err(|e| match e {
                        FtpError::UnexpectedResponse(_) => {
                            FsError::new(&file.path, Reason::NoAppend)
                        }
                        e => fail(&file.path, e),
                    })?
                });
            }
            st.stream
                .as_mut()
                .unwrap()
                .write_all(&data)
                .await
                .map_err(|_| lost(&file.path))?;
            Ok(data)
        }
        .await;
        file.advance(&mut st, r).map(|_| ())
    }

    async fn close(&self, file: FtpFile) -> FsResult<()> {
        let mut st = file.st.into_inner();
        let mut r = Ok(());
        // A new file that got no bytes still has to exist.
        if file.write == Some(true)
            && st.stream.is_none()
            && st.broken.is_none()
            && let Some(ftp) = st.ftp.as_mut()
        {
            match arg(&file.path) {
                Err(e) => r = Err(e),
                Ok(p) => match ftp.put_with_stream(p).await {
                    Ok(s) => st.stream = Some(s),
                    Err(e) => r = Err(fail(&file.path, e)),
                },
            }
        }
        if let Some(s) = st.stream.take() {
            let done = s.finish().await.map_err(|e| fail(&file.path, e));
            // A download stopped early ends with a refusal that means nothing.
            if file.write.is_some() || st.eof {
                r = r.and(done);
            } else if done
                .as_ref()
                .is_err_and(|e| e.reason == Reason::ConnectionLost)
            {
                st.ftp = None;
            }
        }
        if let Some(e) = st.broken {
            return Err(e);
        }
        match (&r, st.ftp) {
            (Err(e), _) if e.reason == Reason::ConnectionLost => {}
            (_, Some(f)) => self.put(f),
            _ => {}
        }
        r
    }

    async fn rename(&self, from: &[u8], to: &[u8], overwrite: bool) -> FsResult<()> {
        // shortcut: FTP has no rename-unless-exists; a name created in between is replaced.
        if !overwrite && self.exists(to).await? {
            return Err(FsError::new(to, Reason::Exists));
        }
        let (a, b) = (arg(from)?, arg(to)?);
        self.run_as(from, false, async |f| f.rename(&a, &b).await)
            .await
    }

    async fn remove_file(&self, path: &[u8]) -> FsResult<()> {
        let p = arg(path)?;
        self.run(path, async |f| f.rm(&p).await).await
    }

    async fn remove_dir(&self, path: &[u8]) -> FsResult<()> {
        let p = arg(path)?;
        self.run(path, async |f| f.rmdir(&p).await).await
    }

    async fn mkdir(&self, path: &[u8]) -> FsResult<()> {
        let p = arg(path)?;
        match self.run_as(path, false, async |f| f.mkdir(&p).await).await {
            // vsftpd answers a bare "Create directory operation failed." for a folder that is
            // already there: ask, so a folder uploaded again merges instead of failing.
            Err(e) if matches!(e.reason, Reason::Other(_)) => match self.stat(path, false).await {
                Ok(_) => Err(FsError::new(path, Reason::Exists)),
                Err(_) => Err(e),
            },
            r => r,
        }
    }

    async fn chmod(&self, path: &[u8], mode: u32) -> FsResult<()> {
        let cmd = format!("CHMOD {:o} {}", mode & 0o7777, arg(path)?);
        self.run_as(path, false, async |f| f.site(&cmd).await.map(|_| ()))
            .await
            .map_err(|e| match e.reason {
                Reason::Other(_) => FsError::new(path, Reason::Other(NO_CHMOD.into())),
                _ => e,
            })
    }

    async fn set_modified(&self, path: &[u8], mtime: u32) -> FsResult<()> {
        // Without MFMT the file keeps the time the server gave it.
        if !self.feats.mfmt {
            return Ok(());
        }
        let cmd = format!("MFMT {} {}", mfmt_time(mtime), arg(path)?);
        self.run_as(path, false, async |f| {
            f.custom_command(&cmd, &[Status::File]).await.map(|_| ())
        })
        .await
    }

    fn chunk(&self) -> u32 {
        MAX_CHUNK
    }
}

impl FtpFile {
    fn new(path: &[u8], write: Option<bool>, ftp: Ftp, pos: u64) -> Self {
        FtpFile {
            path: path.to_vec(),
            write,
            st: tokio::sync::Mutex::new(Open {
                ftp: Some(ftp),
                stream: None,
                pos,
                eof: false,
                broken: None,
            }),
            turn: Notify::new(),
        }
    }

    /// The file's state when the request at `offset` may go. Requests arrive many at once and
    /// in order (the lock is fair). Reads never wait: one out of order restarts the download
    /// there. Writes wait until the data before them is written (or the file breaks).
    async fn wait(&self, offset: u64) -> FsResult<tokio::sync::MutexGuard<'_, Open>> {
        loop {
            let next = self.turn.notified();
            let st = self.st.lock().await;
            if let Some(e) = &st.broken {
                return Err(e.clone());
            }
            if self.write.is_none() || offset <= st.pos {
                return Ok(st);
            }
            drop(st);
            next.await;
        }
    }

    /// Record how far the data got, or that the file is broken, and wake the next in line.
    fn advance(&self, st: &mut Open, r: FsResult<Vec<u8>>) -> FsResult<Vec<u8>> {
        match &r {
            Ok(d) => {
                st.pos += d.len() as u64;
                if self.write.is_none() && d.is_empty() {
                    st.eof = true;
                }
            }
            Err(e) => {
                st.broken = Some(e.clone());
                st.stream = None;
            }
        }
        self.turn.notify_waiters();
        r
    }
}

#[cfg(test)]
mod tests;
