//! Over the live Tor network: run by the nightly job (`--ignored`), never per push.

use std::sync::Arc;

use terminax_core::net::{Progress, Tor as _};
use terminax_tor::Tor;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// DuckDuckGo's onion service.
const ONION: &str = "duckduckgogg42xjoc72x3sjasowoarfbgcmvfimaftt6twagswzczad.onion";

async fn first_bytes(tor: &Tor, host: &str, port: u16, send: &[u8]) -> String {
    let progress: Progress = Arc::new(|pct, phase| eprintln!("tor {pct}% {phase}"));
    let mut s = tor
        .connect(host.into(), port, "nightly".into(), progress)
        .await
        .unwrap_or_else(|e| panic!("{host}: {e}"));
    s.write_all(send).await.unwrap();
    s.flush().await.unwrap();
    let mut b = vec![0u8; 64];
    let n = s.read(&mut b).await.unwrap();
    String::from_utf8_lossy(&b[..n]).into_owned()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "uses the live Tor network"]
async fn bootstraps_and_reaches_an_ssh_server_and_an_onion_service() {
    let dir = std::env::temp_dir().join(format!("terminax-tor-live-{}", std::process::id()));
    let tor = Tor::new(dir.clone());
    let banner = first_bytes(&tor, "sdf.org", 22, b"").await;
    assert!(banner.starts_with("SSH-2.0-"), "{banner:?}");
    let http = first_bytes(&tor, ONION, 80, b"HEAD / HTTP/1.0\r\n\r\n").await;
    assert!(http.starts_with("HTTP/"), "{http:?}");
    assert!(
        dir.join("state").exists(),
        "arti's state lives under the given folder"
    );
    let _ = std::fs::remove_dir_all(dir);
}
