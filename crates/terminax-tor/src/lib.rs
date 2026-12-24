//! Tor through arti (ADR 0014): one client per app, created and bootstrapped on the first Tor
//! connection, never at start. Each Profile gets its own isolation token, so Sessions to
//! different Profiles never share a circuit.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use arti_client::config::{BoolOrAuto, TorClientConfigBuilder};
use arti_client::{ErrorKind, HasKind, IsolationToken, StreamPrefs, TorClient};
use futures::StreamExt;
use terminax_core::net::{BoxFuture, Progress, Stream};

/// Longest a bootstrap may take before the Session that waits for it fails.
pub const BOOTSTRAP_TIMEOUT: Duration = Duration::from_secs(120);
/// Building a circuit and reaching the host, once bootstrapped.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(60);

type Client = TorClient<tor_rtcompat::PreferredRuntime>;

/// The app's Tor client; clones share it.
#[derive(Clone)]
pub struct Tor(Arc<Inner>);

struct Inner {
    /// The app data folder's `tor/`; nothing is written there before the first connection.
    dir: PathBuf,
    client: tokio::sync::Mutex<Option<Arc<Client>>>,
    tokens: Mutex<HashMap<String, IsolationToken>>,
}

impl Tor {
    /// Does no work and touches no file.
    pub fn new(dir: PathBuf) -> Self {
        Tor(Arc::new(Inner {
            dir,
            client: tokio::sync::Mutex::new(None),
            tokens: Mutex::default(),
        }))
    }
}

impl Inner {
    /// The circuit family for Profile `isolation`: the same for each of its Sessions.
    fn token(&self, isolation: &str) -> IsolationToken {
        *self
            .tokens
            .lock()
            .unwrap()
            .entry(isolation.into())
            .or_insert_with(IsolationToken::new)
    }

    async fn client(&self) -> Result<Arc<Client>, String> {
        let mut slot = self.client.lock().await;
        if let Some(c) = &*slot {
            return Ok(c.clone());
        }
        let mut cfg = TorClientConfigBuilder::from_directories(
            self.dir.join("state"),
            self.dir.join("cache"),
        );
        cfg.address_filter().allow_onion_addrs(true);
        let cfg = cfg.build().map_err(|e| format!("Tor's settings: {e}"))?;
        let c = TorClient::builder()
            .config(cfg)
            .create_unbootstrapped()
            .map_err(plain)?;
        *slot = Some(c.clone());
        Ok(c)
    }

    /// Bootstrapped, reporting progress meanwhile. A failure or a timeout drops the client, so
    /// the next attempt starts over.
    async fn ready(&self, progress: &Progress) -> Result<Arc<Client>, String> {
        let c = self.client().await?;
        if c.bootstrap_status().ready_for_traffic() {
            return Ok(c);
        }
        let mut events = c.bootstrap_events();
        let report = async {
            while let Some(s) = events.next().await {
                progress(
                    (s.as_frac() * 100.0).round().clamp(0.0, 100.0) as u8,
                    &s.to_string(),
                );
            }
        };
        let r = tokio::select! {
            r = tokio::time::timeout(BOOTSTRAP_TIMEOUT, c.bootstrap()) => r,
            _ = report => unreachable!("the status stream lasts as long as the client"),
        };
        let failed = match r {
            Ok(Ok(())) => return Ok(c),
            Ok(Err(e)) => format!("Tor could not start: {}", plain(e)),
            Err(_) => format!(
                "Tor did not start within {} seconds; check the network, or use your own Tor service",
                BOOTSTRAP_TIMEOUT.as_secs()
            ),
        };
        let mut slot = self.client.lock().await;
        if slot.as_ref().is_some_and(|s| Arc::ptr_eq(s, &c)) {
            *slot = None;
        }
        Err(failed)
    }
}

/// arti's reason, in the words a user can act on.
fn plain(e: arti_client::Error) -> String {
    let said = match e.kind() {
        ErrorKind::RemoteHostNotFound => "the exit relay could not find the host",
        ErrorKind::RemoteConnectionRefused => "the host refused the connection",
        ErrorKind::RemoteNetworkTimeout => "the host did not answer",
        ErrorKind::ExitPolicyRejected => "no exit relay allows connections to that port",
        ErrorKind::OnionServiceNotFound => "the onion service was not found",
        ErrorKind::OnionServiceConnectionFailed => "the onion service did not answer",
        ErrorKind::TorNetworkTimeout | ErrorKind::TorAccessFailed => {
            "the Tor network could not be reached"
        }
        _ => return e.to_string(),
    };
    said.into()
}

impl terminax_core::net::Tor for Tor {
    fn connect(
        &self,
        host: String,
        port: u16,
        isolation: String,
        progress: Progress,
    ) -> BoxFuture<Result<Stream, String>> {
        let token = self.0.token(&isolation);
        let me = self.0.clone();
        Box::pin(async move {
            let c = me.ready(&progress).await?;
            let mut prefs = StreamPrefs::new();
            prefs
                .set_isolation(token)
                .connect_to_onion_services(BoolOrAuto::Explicit(true));
            let s =
                tokio::time::timeout(CONNECT_TIMEOUT, c.connect_with_prefs((host, port), &prefs))
                    .await
                    .map_err(|_| "no circuit reached the host within 60 seconds".to_string())?
                    .map_err(plain)?;
            Ok(Box::new(s) as Stream)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_profile_has_its_own_circuit_family() {
        let tor = Tor::new(std::env::temp_dir().join("terminax-tor-tokens"));
        let a = tor.0.token("profile-a");
        assert_eq!(
            a,
            tor.0.token("profile-a"),
            "Sessions of one Profile may share"
        );
        assert_ne!(a, tor.0.token("profile-b"));
        assert_ne!(
            a,
            Tor::new(PathBuf::new()).0.token("profile-a"),
            "a new client hands out new tokens"
        );
    }

    #[test]
    fn nothing_starts_before_a_tor_route_is_used() {
        let dir = std::env::temp_dir().join(format!("terminax-tor-lazy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let tor = Tor::new(dir.clone());
        let _ = tor.0.token("p");
        assert!(!dir.exists(), "no tor/ folder until a Tor connection");
        assert!(
            tor.0.client.try_lock().unwrap().is_none(),
            "no client until then"
        );
    }
}
