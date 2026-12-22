//! An in-process SSH server for tests: user `alice`, password `s3cret-pw`. It echoes input,
//! reports PTY sizes, and `exit N` ends the shell with code N.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use russh::keys::ssh_key::private::Ed25519Keypair;
use russh::keys::{PrivateKey, PublicKey};
use russh::server::{self, Auth, Msg, Server as _, Session};
use russh::{Channel, ChannelId};
use tokio::net::TcpListener;

use super::RUNTIME;

pub const USER: &str = "alice";
pub const PASSWORD: &str = "s3cret-pw";

#[derive(Clone, Default)]
pub struct Seen {
    pub auth_attempts: Arc<AtomicUsize>,
    /// The PTY size requested, then each resize.
    pub sizes: Arc<Mutex<Vec<(u32, u32)>>>,
    pub term: Arc<Mutex<String>>,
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
    let mut srv = Srv { seen: seen.clone() };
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
            Auth::Accept
        } else {
            Auth::reject()
        })
    }

    async fn channel_open_session(
        &mut self,
        _: Channel<Msg>,
        reply: server::ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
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
