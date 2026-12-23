//! An in-process SSH server for tests: user `alice`, password `s3cret-pw`. It echoes input,
//! reports PTY sizes, and `exit N` ends the shell with code N.

use std::collections::HashSet;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use russh::keys::ssh_key::private::Ed25519Keypair;
use russh::keys::{PrivateKey, PublicKey};
use russh::server::{self, Auth, Msg, Server as _, Session};
use russh::{Channel, ChannelId};
use tokio::net::{TcpListener, TcpStream};

use super::RUNTIME;

pub const USER: &str = "alice";
pub const PASSWORD: &str = "s3cret-pw";
pub const CODE: &str = "424242";

/// Public keys the server accepts for `alice`.
pub fn authorized() -> Vec<PublicKey> {
    [
        include_str!("testkeys/ed25519.pub"),
        include_str!("testkeys/ecdsa.pub"),
        include_str!("testkeys/rsa.pub"),
        include_str!("testkeys/encrypted.pub"),
    ]
    .iter()
    .map(|l| PublicKey::from_openssh(l.trim()).unwrap())
    .collect()
}

#[derive(Clone, Default)]
pub struct Seen {
    pub auth_attempts: Arc<AtomicUsize>,
    /// Methods that logged in, e.g. "publickey".
    pub accepted: Arc<Mutex<Vec<&'static str>>>,
    /// The PTY size requested, then each resize.
    pub sizes: Arc<Mutex<Vec<(u32, u32)>>>,
    pub term: Arc<Mutex<String>>,
    /// `host:port` of each forwarding asked of this server as a Jump Host.
    pub forwards: Arc<Mutex<Vec<String>>>,
}

impl Seen {
    pub fn auths(&self) -> usize {
        self.auth_attempts.load(Ordering::SeqCst)
    }
}

pub struct Fixture {
    pub addr: SocketAddr,
    pub key: PublicKey,
    pub seen: Seen,
}

/// Start a server whose host key is derived from `seed`, so two seeds make a "changed" key.
pub fn start(seed: u8) -> Fixture {
    let key = PrivateKey::from(Ed25519Keypair::from_seed(&[seed; 32]));
    let public = key.public_key().clone();
    let config = Arc::new(server::Config {
        keys: vec![key],
        auth_rejection_time: Duration::ZERO,
        auth_rejection_time_initial: Some(Duration::ZERO),
        ..Default::default()
    });
    let seen = Seen::default();
    let listener = RUNTIME.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
    let addr = listener.local_addr().unwrap();
    let mut srv = Srv {
        seen: seen.clone(),
        ki_step: 0,
        shells: HashSet::new(),
    };
    RUNTIME.spawn(async move {
        let _ = srv.run_on_socket(config, &listener).await;
    });
    Fixture {
        addr,
        key: public,
        seen,
    }
}

#[derive(Clone)]
struct Srv {
    seen: Seen,
    /// Keyboard-interactive: 0 nothing asked, 1 password asked, 2 code asked.
    ki_step: u8,
    /// Shell channels; forwarded (Jump Host) channels are not echoed.
    shells: HashSet<ChannelId>,
}

impl server::Server for Srv {
    type Handler = Self;
    fn new_client(&mut self, _: Option<SocketAddr>) -> Self {
        self.clone()
    }
}

impl server::Handler for Srv {
    type Error = russh::Error;

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        self.seen.auth_attempts.fetch_add(1, Ordering::SeqCst);
        Ok(if user == USER && password == PASSWORD {
            self.seen.accepted.lock().unwrap().push("password");
            Auth::Accept
        } else {
            Auth::reject()
        })
    }

    async fn auth_publickey(
        &mut self,
        user: &str,
        key: server::VerifiedPublicKey<'_>,
    ) -> Result<Auth, Self::Error> {
        self.seen.auth_attempts.fetch_add(1, Ordering::SeqCst);
        let ok = user == USER
            && authorized()
                .iter()
                .any(|k| k.key_data() == key.public_key.key_data());
        if ok {
            self.seen.accepted.lock().unwrap().push("publickey");
        }
        Ok(if ok { Auth::Accept } else { Auth::reject() })
    }

    /// Two screens: the password (masked), then a one-time code (shown).
    async fn auth_keyboard_interactive<'a>(
        &'a mut self,
        user: &str,
        _: &str,
        response: Option<server::Response<'a>>,
    ) -> Result<Auth, Self::Error> {
        self.seen.auth_attempts.fetch_add(1, Ordering::SeqCst);
        let answer = response
            .and_then(|mut r| r.next())
            .map(|b| String::from_utf8_lossy(&b).into_owned());
        let ask = |prompt: &'static str, echo: bool| Auth::Partial {
            name: "Two-step login".into(),
            instructions: "".into(),
            prompts: vec![(prompt.into(), echo)].into(),
        };
        let next = match (self.ki_step, answer.as_deref()) {
            (0, _) if user == USER => (1, ask("Password: ", false)),
            (1, Some(PASSWORD)) => (2, ask("Verification code: ", true)),
            (2, Some(CODE)) => {
                self.seen
                    .accepted
                    .lock()
                    .unwrap()
                    .push("keyboard-interactive");
                (0, Auth::Accept)
            }
            _ => (0, Auth::reject()),
        };
        self.ki_step = next.0;
        Ok(next.1)
    }

    /// Acts as a Jump Host: connects to `host:port` and joins it to the channel.
    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        host: &str,
        port: u32,
        _: &str,
        _: u32,
        reply: server::ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        self.seen
            .forwards
            .lock()
            .unwrap()
            .push(format!("{host}:{port}"));
        let port = u16::try_from(port).unwrap_or(0);
        match TcpStream::connect((host, port)).await {
            Ok(mut tcp) => {
                reply.accept().await;
                RUNTIME.spawn(async move {
                    let mut ch = channel.into_stream();
                    let _ = tokio::io::copy_bidirectional(&mut ch, &mut tcp).await;
                });
            }
            Err(_) => reply.reject(russh::ChannelOpenFailure::ConnectFailed).await,
        }
        Ok(())
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: server::ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        self.shells.insert(channel.id());
        reply.accept().await;
        Ok(())
    }

    async fn pty_request(
        &mut self,
        _: ChannelId,
        term: &str,
        cols: u32,
        rows: u32,
        _: u32,
        _: u32,
        _: &[(russh::Pty, u32)],
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        *self.seen.term.lock().unwrap() = term.into();
        self.seen.sizes.lock().unwrap().push((cols, rows));
        Ok(())
    }

    async fn shell_request(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.data(channel, b"ready\r\n".to_vec())?;
        Ok(())
    }

    async fn window_change_request(
        &mut self,
        _: ChannelId,
        cols: u32,
        rows: u32,
        _: u32,
        _: u32,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        self.seen.sizes.lock().unwrap().push((cols, rows));
        Ok(())
    }

    async fn data(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if !self.shells.contains(&channel) {
            return Ok(());
        }
        let text = String::from_utf8_lossy(data);
        if let Some(code) = text
            .trim()
            .strip_prefix("exit ")
            .and_then(|c| c.parse().ok())
        {
            session.exit_status_request(channel, code)?;
            session.eof(channel)?;
            session.close(channel)?;
        } else {
            session.data(channel, data.to_vec())?;
        }
        Ok(())
    }
}
