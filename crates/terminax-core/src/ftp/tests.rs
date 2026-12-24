use super::*;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::TcpListener;

/// A scripted FTP server that answers `EPSV` (`epsv`) or refuses it, and whose `PASV` reply
/// names another host (10.255.255.1). Lists one file; returns the data connection's peer and
/// the passive commands it was sent.
/// The data connection's peer, and the passive commands the server was sent.
type Seen = (Option<std::net::IpAddr>, Vec<String>);

fn scripted(epsv: bool) -> (u16, tokio::task::JoinHandle<Seen>) {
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
        let (mut peer, mut passive) = (None, Vec::new());
        while let Ok(Some(l)) = lines.next_line().await {
            let verb = l.split(' ').next().unwrap().to_owned();
            let reply = match verb.as_str() {
                "USER" => "331 password\r\n".into(),
                "PASS" => "230 in\r\n".into(),
                "TYPE" | "CWD" => "200 ok\r\n".into(),
                "EPSV" if epsv => {
                    passive.push(verb);
                    format!("229 Entering Extended Passive Mode (|||{dport}|)\r\n")
                }
                "PASV" => {
                    passive.push(verb);
                    format!(
                        "227 Entering Passive Mode (10,255,255,1,{},{})\r\n",
                        dport >> 8,
                        dport & 0xff
                    )
                }
                "LIST" => {
                    w.write_all(b"150 here\r\n").await.unwrap();
                    let (mut d, addr) = data.accept().await.unwrap();
                    peer = Some(addr.ip());
                    d.write_all(b"-rw-r--r-- 1 u g 5 Jan  1  2024 hello.txt\r\n")
                        .await
                        .unwrap();
                    drop(d);
                    "226 done\r\n".into()
                }
                "QUIT" => break,
                _ => "502 no\r\n".into(),
            };
            w.write_all(reply.as_bytes()).await.unwrap();
        }
        (peer, passive)
    });
    (port, server)
}

fn list_one(port: u16) {
    let rt = crate::ssh::runtime();
    let s = rt
        .block_on(connect(Target {
            host: "127.0.0.1".into(),
            port,
            security: Security::None,
            user: Some("u".into()),
            password: Zeroizing::new("p".into()),
            known: None,
            via: Default::default(),
        }))
        .unwrap_or_else(|e| panic!("{e}"));
    let mut got = Vec::new();
    rt.block_on(s.list(b"/", &mut |b| got.extend(b))).unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].name, b"hello.txt");
}

/// EPSV refused: PASV is used, and the host its reply names is not followed.
#[test]
fn a_pasv_reply_naming_another_host_is_not_followed() {
    let (port, server) = scripted(false);
    list_one(port);
    let (peer, passive) = crate::ssh::runtime().block_on(server).unwrap();
    assert_eq!(peer.map(|p| p.to_string()).as_deref(), Some("127.0.0.1"));
    assert_eq!(
        passive,
        ["PASV"],
        "EPSV was refused once, then not asked again"
    );
}

/// EPSV answered: it is used for data, PASV never sent.
#[test]
fn epsv_is_used_when_the_server_offers_it() {
    let (port, server) = scripted(true);
    list_one(port);
    let (peer, passive) = crate::ssh::runtime().block_on(server).unwrap();
    assert_eq!(peer.map(|p| p.to_string()).as_deref(), Some("127.0.0.1"));
    assert_eq!(passive, ["EPSV", "EPSV"], "the probe, then the listing");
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

#[test]
fn site_help_says_whether_chmod_works() {
    assert_eq!(chmod_listed(b"214 CHMOD UMASK HELP"), Some(true), "vsftpd");
    assert_eq!(
        chmod_listed(b"214 UMASK HELP"),
        Some(false),
        "vsftpd, chmod_enable=NO"
    );
    let proftpd = b"214-The following SITE commands are recognized (* =>'s unimplemented)\n CPFR <sp> pathname\n HELP\n CHGRP\n CHMOD\n214 Direct comments to root";
    assert_eq!(chmod_listed(proftpd), Some(true), "ProFTPD");
    assert_eq!(
        chmod_listed(b"214-x\n CHMOD*\n214 end"),
        Some(false),
        "marked unimplemented"
    );
    let refused = |code: u32| {
        site_refused(&FtpError::UnexpectedResponse(suppaftp::types::Response {
            status: Status::from(code),
            body: Vec::new(),
        }))
    };
    assert_eq!(
        refused(550),
        Some(false),
        "vsftpd refuses SITE to anonymous users"
    );
    assert_eq!(refused(502), None, "not implemented: unknown");
}
