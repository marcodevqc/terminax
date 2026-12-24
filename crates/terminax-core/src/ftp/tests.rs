use super::*;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::TcpListener;

/// A scripted FTP server whose `PASV` reply names another host (10.255.255.1): the listing
/// must still arrive, over a data connection to the control connection's address.
#[test]
fn a_pasv_reply_naming_another_host_is_not_followed() {
    let rt = crate::ssh::runtime();
    let control = rt.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
    let data = rt.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
    let (port, dport) = (
        control.local_addr().unwrap().port(),
        data.local_addr().unwrap().port(),
    );
    let server = rt.spawn(async move {
        let (s, _) = control.accept().await.unwrap();
        let (r, mut w) = s.into_split();
        let mut lines = BufReader::new(r).lines();
        w.write_all(b"220 scripted\r\n").await.unwrap();
        let mut peer = None;
        while let Ok(Some(l)) = lines.next_line().await {
            let reply: &[u8] = match l.split(' ').next().unwrap() {
                "USER" => b"331 password\r\n",
                "PASS" => b"230 in\r\n",
                "TYPE" | "CWD" => b"200 ok\r\n",
                "PASV" => {
                    let p = format!(
                        "227 Entering Passive Mode (10,255,255,1,{},{})\r\n",
                        dport >> 8,
                        dport & 0xff
                    );
                    w.write_all(p.as_bytes()).await.unwrap();
                    continue;
                }
                "LIST" => {
                    w.write_all(b"150 here\r\n").await.unwrap();
                    let (mut d, addr) = data.accept().await.unwrap();
                    peer = Some(addr.ip());
                    d.write_all(b"-rw-r--r-- 1 u g 5 Jan  1  2024 hello.txt\r\n")
                        .await
                        .unwrap();
                    drop(d);
                    b"226 done\r\n"
                }
                "QUIT" => break,
                _ => b"502 no\r\n",
            };
            w.write_all(reply).await.unwrap();
        }
        peer
    });
    let s = rt
        .block_on(connect(Target {
            host: "127.0.0.1".into(),
            port,
            security: Security::None,
            user: Some("u".into()),
            password: Zeroizing::new("p".into()),
            known: None,
        }))
        .unwrap_or_else(|e| panic!("{e}"));
    let mut got = Vec::new();
    rt.block_on(s.list(b"/", &mut |b| got.extend(b))).unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].name, b"hello.txt");
    drop(s);
    let peer = rt.block_on(server).unwrap();
    assert_eq!(peer.map(|p| p.to_string()).as_deref(), Some("127.0.0.1"));
}

#[test]
fn paths_and_times() {
    assert_eq!(normalize(b"/a/./b/../c/"), b"/a/c");
    assert_eq!(normalize(b"/../.."), b"/");
    assert_eq!(mfmt_time(1_700_000_000), "20231114221320");
    assert_eq!(list::stamp(b"20231114221320"), Some(1_700_000_000));
    assert_eq!(shown("abcd"), "AB:CD");
}

#[test]
fn bare_refusals_mean_missing_only_for_lookups() {
    let r = |code: u32, body: &str| {
        FtpError::UnexpectedResponse(suppaftp::types::Response {
            status: Status::from(code),
            body: body.as_bytes().to_vec(),
        })
    };
    assert_eq!(fail(b"/x", r(550, "550 Failed.")).reason, Reason::NotFound);
    assert_eq!(
        fail_as(
            b"/x",
            r(550, "550 Create directory operation failed."),
            false
        )
        .reason,
        Reason::Other("Create directory operation failed.".into())
    );
    assert_eq!(
        fail_as(b"/x", r(550, "550 /x: No such file or directory"), false).reason,
        Reason::NotFound
    );
    assert_eq!(
        fail(b"/x", r(550, "550 /x: Permission denied")).reason,
        Reason::PermissionDenied
    );
    assert_eq!(
        fail(b"/x", r(421, "421 bye")).reason,
        Reason::ConnectionLost
    );
    assert_eq!(
        fail(
            b"/x",
            FtpError::ConnectionError(io::ErrorKind::BrokenPipe.into())
        )
        .reason,
        Reason::ConnectionLost
    );
}

#[test]
fn a_name_with_a_line_break_never_reaches_the_server() {
    for bad in [&b"a\r\nDELE important"[..], b"a\nb", b"a\rb", b"a\0b"] {
        assert!(arg(bad).is_err(), "{bad:?}");
        assert!(!list::usable(bad), "{bad:?}");
    }
    assert_eq!(arg(b"caf\xe9 & more").unwrap(), "café & more");
}
