use super::*;
use tokio::net::TcpListener;
use tokio::sync::oneshot;

/// How the in-process proxy behaves.
#[derive(Clone)]
enum Mode {
    /// Picks no login, then echoes.
    Open,
    /// Wants this user name and password, then echoes.
    Login(&'static str, &'static str),
    /// Answers CONNECT with this reply code.
    Refuse(u8),
    /// Reads the greeting, writes these bytes, then hangs up.
    Raw(Vec<u8>),
    /// Reads the greeting, writes these bytes, then holds the connection open, silent.
    Hold(Vec<u8>),
}

/// A SOCKS5 proxy on a free loopback port; the receiver gets the CONNECT target it was asked for.
async fn proxy(mode: Mode) -> (u16, oneshot::Receiver<(Addr, u16)>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let (tx, rx) = oneshot::channel();
    tokio::spawn(async move {
        let (mut s, _) = l.accept().await.unwrap();
        let mut head = [0u8; 2];
        s.read_exact(&mut head).await.unwrap();
        let mut methods = vec![0u8; head[1] as usize];
        s.read_exact(&mut methods).await.unwrap();
        match &mode {
            Mode::Raw(b) => {
                s.write_all(b).await.unwrap();
                // End our side, then read what the client sends until it hangs up: closing with
                // its request unread makes Windows reset the connection, losing the reply above.
                let _ = s.shutdown().await;
                let mut sink = [0u8; 512];
                while matches!(s.read(&mut sink).await, Ok(n) if n > 0) {}
                return;
            }
            Mode::Hold(b) => {
                s.write_all(b).await.unwrap();
                tokio::time::sleep(Duration::from_secs(3600)).await;
                return;
            }
            Mode::Login(user, pass) => {
                if !methods.contains(&2) {
                    s.write_all(&[5, 0xff]).await.unwrap();
                    return;
                }
                s.write_all(&[5, 2]).await.unwrap();
                let mut v = [0u8; 2];
                s.read_exact(&mut v).await.unwrap();
                let mut u = vec![0u8; v[1] as usize];
                s.read_exact(&mut u).await.unwrap();
                let mut pl = [0u8; 1];
                s.read_exact(&mut pl).await.unwrap();
                let mut p = vec![0u8; pl[0] as usize];
                s.read_exact(&mut p).await.unwrap();
                let ok = u == user.as_bytes() && p == pass.as_bytes();
                s.write_all(&[1, if ok { 0 } else { 1 }]).await.unwrap();
                if !ok {
                    return;
                }
            }
            _ => s.write_all(&[5, 0]).await.unwrap(),
        }
        let mut req = [0u8; 4];
        s.read_exact(&mut req).await.unwrap();
        let target = read_addr(&mut s, req[3]).await.unwrap();
        let _ = tx.send(target);
        if let Mode::Refuse(code) = mode {
            reply_socks5(&mut s, code).await.unwrap();
            return;
        }
        reply_socks5(&mut s, 0).await.unwrap();
        let (mut r, mut w) = s.split();
        let _ = tokio::io::copy(&mut r, &mut w).await;
    });
    (port, rx)
}

fn via(port: u16, login: Option<(&str, &str)>) -> Via {
    Via::Socks5 {
        host: "127.0.0.1".into(),
        port,
        login: login.map(|(u, p)| (u.into(), Zeroizing::new(p.into()))),
    }
}

async fn echo(s: &mut Stream) {
    s.write_all(b"ping").await.unwrap();
    let mut b = [0u8; 4];
    s.read_exact(&mut b).await.unwrap();
    assert_eq!(&b, b"ping");
}

async fn fails(mode: Mode, login: Option<(&str, &str)>) -> String {
    let (port, _) = proxy(mode).await;
    match dial(&via(port, login), "db.internal", 5432).await {
        Ok(_) => panic!("should fail"),
        Err(e) => e.to_string(),
    }
}

#[tokio::test]
async fn no_login_connects_and_sends_the_name_not_an_address() {
    let (port, target) = proxy(Mode::Open).await;
    let mut s = dial(&via(port, None), "db.internal", 5432).await.unwrap();
    echo(&mut s).await;
    assert_eq!(
        target.await.unwrap(),
        (Addr::Name("db.internal".into()), 5432),
        "address type 3: no lookup on this machine"
    );
}

#[tokio::test]
async fn an_address_is_sent_as_an_address() {
    let (port, target) = proxy(Mode::Open).await;
    dial(&via(port, None), "10.1.2.3", 22).await.unwrap();
    assert_eq!(
        target.await.unwrap(),
        (Addr::Ip("10.1.2.3".parse().unwrap()), 22)
    );
    let (port, target) = proxy(Mode::Open).await;
    dial(&via(port, None), "[::1]", 22).await.unwrap();
    assert_eq!(
        target.await.unwrap(),
        (Addr::Ip("::1".parse().unwrap()), 22)
    );
}

#[tokio::test]
async fn a_password_login() {
    let (port, _) = proxy(Mode::Login("alice", "s3cret")).await;
    let mut s = dial(&via(port, Some(("alice", "s3cret"))), "h", 1)
        .await
        .unwrap();
    echo(&mut s).await;
    let e = fails(Mode::Login("alice", "s3cret"), Some(("alice", "nope"))).await;
    assert!(e.contains("refused the user name or password"), "{e}");
    let e = fails(Mode::Login("alice", "s3cret"), None).await;
    assert!(e.contains("accepts none of the login methods"), "{e}");
}

/// RFC 1929's reply starts with its own version, 1: anything else is not a SOCKS5 proxy.
#[tokio::test]
async fn a_login_reply_of_another_version_is_refused() {
    let e = fails(Mode::Hold(vec![5, 2, 5, 0]), Some(("alice", "s3cret"))).await;
    assert!(e.contains("unknown version (5)"), "{e}");
}

#[tokio::test]
async fn a_refused_connect_names_the_proxy() {
    let e = fails(Mode::Refuse(5), None).await;
    assert!(e.starts_with("the SOCKS5 proxy 127.0.0.1:"), "{e}");
    assert!(
        e.contains("refused the connection to db.internal:5432: connection refused"),
        "{e}"
    );
}

#[tokio::test]
async fn truncated_and_hostile_replies_fail_cleanly() {
    let cases: Vec<(Vec<u8>, &str)> = vec![
        (vec![5], "middle of its reply"),
        (vec![4, 0], "not a SOCKS5 proxy"),
        (vec![5, 2], "asks for a user name"),
        (vec![5, 9], "not offered"),
        (vec![5, 0, 5, 0, 0, 9, 0, 0], "malformed"),
        (vec![5, 0, 5, 0, 1, 3, 0], "malformed"),
        (vec![5, 0, 6, 0, 0, 1], "not SOCKS5"),
        (
            vec![5, 0, 5, 0, 0, 3, 3, b'a', b'\n', b'c', 0, 0],
            "malformed",
        ),
    ];
    for (bytes, want) in cases {
        let (port, _) = proxy(Mode::Raw(bytes.clone())).await;
        let e = match dial(&via(port, None), "h", 1).await {
            Ok(_) => panic!("{bytes:?} should fail"),
            Err(e) => e.to_string(),
        };
        assert!(e.contains(want), "{bytes:?}: {e}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_proxy_that_stops_answering_times_out() {
    // A valid method choice, then silence after the CONNECT.
    let (port, _) = proxy(Mode::Hold(vec![5, 0])).await;
    let e = match dial(&via(port, None), "h", 1).await {
        Ok(_) => panic!("should time out"),
        Err(e) => e.to_string(),
    };
    assert!(e.contains("within 15 seconds"), "{e}");
}

#[tokio::test]
async fn onion_hosts_need_a_proxy() {
    let e = match dial(&Via::Direct, "abc.onion", 22).await {
        Ok(_) => panic!("refused"),
        Err(e) => e.to_string(),
    };
    assert!(e.contains("only be reached through Tor"), "{e}");
    let (port, target) = proxy(Mode::Open).await;
    dial(&via(port, None), "abc.onion", 22).await.unwrap();
    assert_eq!(target.await.unwrap().0, Addr::Name("abc.onion".into()));
}

#[tokio::test]
async fn the_server_half_reads_a_connect_and_refuses_the_rest() {
    let (mut a, mut b) = tokio::io::duplex(256);
    let server = tokio::spawn(async move {
        let t = accept_socks5(&mut b).await.unwrap();
        reply_socks5(&mut b, 0).await.unwrap();
        t
    });
    connect_socks5(&mut a, None, "example.com", 80)
        .await
        .unwrap();
    assert_eq!(
        server.await.unwrap(),
        (Addr::Name("example.com".into()), 80)
    );

    // BIND (2) is not supported, and the client hears why.
    let (mut a, mut b) = tokio::io::duplex(256);
    let server = tokio::spawn(async move { accept_socks5(&mut b).await.is_err() });
    a.write_all(&[5, 1, 0, 5, 2, 0, 1, 1, 2, 3, 4, 0, 80])
        .await
        .unwrap();
    let mut r = [0u8; 6];
    a.read_exact(&mut r).await.unwrap();
    assert_eq!(r[..2], [5, 0], "no login");
    assert_eq!(r[3], 7, "command not supported");
    assert!(server.await.unwrap());

    // A client that wants a login is turned away.
    let (mut a, mut b) = tokio::io::duplex(256);
    let server = tokio::spawn(async move { accept_socks5(&mut b).await.is_err() });
    a.write_all(&[5, 1, 2]).await.unwrap();
    let mut r = [0u8; 2];
    a.read_exact(&mut r).await.unwrap();
    assert_eq!(r, [5, 0xff]);
    assert!(server.await.unwrap());
}

/// ADR 0013: no protocol may reach the network around [`dial`].
#[test]
fn nothing_connects_around_the_dial_seam() {
    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = vec![];
    walk(&src, &mut files);
    let mut found = vec![];
    for f in files {
        let name = f.file_name().unwrap().to_string_lossy().into_owned();
        // x11.rs dials the user's own X server (M7-03), never a host a Profile names.
        if f.ends_with("net.rs")
            || name.contains("test")
            || name == "fixture.rs"
            || name == "x11.rs"
        {
            continue;
        }
        let text = std::fs::read_to_string(&f).unwrap();
        // Code after the first test module is test code.
        let code = text.split("#[cfg(test)]").next().unwrap();
        for needle in ["TcpStream::connect", "client::connect(", "lookup_host"] {
            if code.contains(needle) {
                found.push(format!("{}: {needle}", f.display()));
            }
        }
    }
    assert!(found.is_empty(), "connects around net::dial: {found:?}");
}
