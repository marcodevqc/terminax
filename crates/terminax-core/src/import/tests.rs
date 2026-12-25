use super::ssh_config::{self, Env};
use super::*;

const REG: &str = include_str!("fixtures/putty.reg");
const MOBA: &str = include_str!("fixtures/sessions.mxtsessions");

fn named<'a>(plan: &'a Plan, name: &str) -> &'a Planned {
    plan.profiles
        .iter()
        .find(|p| p.name == name)
        .unwrap_or_else(|| panic!("{name} not planned: {plan:#?}"))
}

fn skipped(plan: &Plan, name: &str) -> String {
    plan.skipped
        .iter()
        .find(|s| s.name == name)
        .unwrap_or_else(|| panic!("{name} not skipped: {plan:#?}"))
        .reason
        .clone()
}

fn utf16le(s: &str) -> Vec<u8> {
    let mut out = vec![0xFF, 0xFE];
    out.extend(s.encode_utf16().flat_map(u16::to_le_bytes));
    out
}

#[test]
fn putty_sessions_from_a_reg_export() {
    // regedit writes UTF-16 with CRLF; `reg export` of old versions writes ANSI.
    let wide = putty::parse(&utf16le(&REG.replace('\n', "\r\n"))).unwrap();
    let plan = putty::parse(REG.as_bytes()).unwrap();
    assert_eq!(wide, plan);

    let web = named(&plan, "web 1");
    assert_eq!(web.folder, "prod");
    assert_eq!(
        (web.host.as_str(), web.port, web.user.as_str()),
        ("web1.example.net", 22, "deploy")
    );
    assert_eq!(web.key_path.as_deref(), Some(r"C:\Users\ann\keys\web.ppk"));
    assert_eq!(
        web.logins,
        [Login::Key, Login::Password],
        "TryAgent=0 leaves out the agent"
    );
    assert_eq!(
        web.route,
        crate::profile::Route::Socks5 {
            host: "socks.example.net".into(),
            port: 1080,
            user: "ann".into(),
            own_tor: false,
        },
        "PuTTY's SOCKS 5 proxy is the Profile's route"
    );
    assert!(web.notes.is_empty(), "{:?}", web.notes);

    let sw = named(&plan, "switch");
    assert_eq!(
        (sw.protocol, sw.user.as_str(), sw.host.as_str(), sw.port),
        (Protocol::Telnet, "admin", "10.0.0.2", 23)
    );
    assert!(sw.logins.is_empty());

    let cafe = named(&plan, "café");
    assert_eq!(
        (cafe.port, cafe.logins.as_slice()),
        (22, &[Login::Agent, Login::Password][..])
    );

    assert!(skipped(&plan, "Default Settings").contains("defaults"));
    assert!(skipped(&plan, "console").contains("no serial line"));
    assert!(
        skipped(&plan, "smb").contains("out of range"),
        "a UNC path is never a port"
    );
    let usb = named(&plan, "switch console");
    assert_eq!(
        (usb.folder.as_str(), usb.protocol, usb.host.as_str()),
        ("lab", Protocol::Serial, "/dev/ttyUSB0")
    );
    let spec = usb.serial.clone().unwrap();
    assert_eq!(spec.summary(), "115200 7E2");
    assert_eq!(spec.flow, crate::serial::FlowControl::RtsCts);
    assert!(usb.notes.is_empty(), "{:?}", usb.notes);
    assert!(skipped(&plan, "empty").contains("no host"));
    assert_eq!(plan.keys, [r"C:\Users\ann\keys\web.ppk"]);
    assert!(plan.notes[0].contains("no passwords"));
    assert!(putty::parse(b"[core]\nname=x").is_err());
}

fn config(main: &str, files: &[(&str, &str)]) -> Plan {
    let env = Env {
        home: "/home/ann",
        user: "ann",
    };
    let mut include = |pattern: &str, _left: usize| {
        files
            .iter()
            .filter(|(name, _)| ssh_config_wild(pattern, name))
            .map(|(n, d)| (n.to_string(), d.as_bytes().to_vec()))
            .collect()
    };
    ssh_config::parse(main.as_bytes(), &env, &mut include)
}

/// The test's stand-in for the file system: `*` only.
fn ssh_config_wild(pattern: &str, name: &str) -> bool {
    match pattern.split_once('*') {
        Some((a, b)) => name.starts_with(a) && name.ends_with(b) && name.len() >= a.len() + b.len(),
        None => pattern == name,
    }
}

#[test]
fn ssh_config_hosts_resolve_like_ssh() {
    let plan = config(
        "\
# global defaults come first and win
User ops
Include conf.d/*.conf

Host web web-alias
    HostName %h.example.net
    Port 2222
    IdentityFile ~/.ssh/id_%u_%h
    IdentityFile ~/.ssh/second

Host db
    HostName db.internal
    User postgres
    ProxyJump bastion,edge
    IdentitiesOnly yes
    IdentityFile ~/.ssh/db

Host *.example.net !secret.example.net
    ForwardAgent yes
    Port 2200

Match host db
    User nobody

Host = \"quoted\"
    ProxyJump alice@other:2022
    Compression yes
",
        &[(
            "/home/ann/.ssh/conf.d/bastion.conf",
            "Host bastion\n  HostName bastion.example.net\n  User root\n",
        )],
    );
    let web = named(&plan, "web");
    assert_eq!(
        (web.host.as_str(), web.port, web.user.as_str()),
        ("web.example.net", 2222, "ops")
    );
    assert_eq!(
        web.key_path.as_deref(),
        Some("/home/ann/.ssh/id_ann_web.example.net")
    );
    assert_eq!(web.logins, [Login::Key, Login::Agent, Login::Password]);
    assert!(web.notes.iter().any(|n| n.contains("first IdentityFile")));
    // web-alias points elsewhere (its own HostName), so it is a Profile of its own.
    assert_eq!(named(&plan, "web-alias").host, "web-alias.example.net");

    let bastion = named(&plan, "bastion");
    // `User ops` came first, so it wins over the Include's `User root`, as in ssh.
    assert_eq!(
        (bastion.host.as_str(), bastion.user.as_str()),
        ("bastion.example.net", "ops")
    );

    let db = named(&plan, "db");
    assert_eq!(db.user, "ops", "the global User was first");
    assert_eq!(
        db.logins,
        [Login::Key, Login::Password],
        "IdentitiesOnly leaves out the agent"
    );
    let jump = db.jump.expect("bastion is db's Jump Host");
    assert_eq!(plan.profiles[jump].name, "bastion");
    assert!(db.notes.iter().any(|n| n.contains("2 hosts")));

    let q = named(&plan, "quoted");
    let other = &plan.profiles[q.jump.unwrap()];
    assert_eq!(
        (other.host.as_str(), other.port, other.user.as_str()),
        ("other", 2022, "alice")
    );
    assert_eq!(other.name, "alice@other:2022");

    assert!(skipped(&plan, "*.example.net").contains("pattern"));
    assert!(skipped(&plan, "!secret.example.net").contains("pattern"));
    assert!(plan.notes.iter().any(|n| n.contains("Match")));
    assert_eq!(plan.ignored, 2, "ForwardAgent and Compression");
}

#[test]
fn ssh_config_includes_are_bounded() {
    // A file including itself stops at the depth cap instead of looping.
    let looped = config(
        "Include loop\nHost a\n",
        &[("/home/ann/.ssh/loop", "Include loop\n")],
    );
    assert!(looped.notes.iter().any(|n| n.contains("8 deep")));
    assert_eq!(looped.profiles.len(), 1);
    // Jump Hosts that point at each other: one link is kept, the loop is refused.
    let plan = config("Host a\n ProxyJump b\nHost b\n ProxyJump a\n", &[]);
    let (a, b) = (named(&plan, "a"), named(&plan, "b"));
    assert!(a.jump.is_some() != b.jump.is_some());
}

#[test]
fn mobaxterm_sessions() {
    let plan = moba::parse(MOBA.as_bytes()).unwrap();
    let bastion = named(&plan, "bastion");
    assert_eq!(
        (bastion.host.as_str(), bastion.port, bastion.user.as_str()),
        ("bastion.example.net", 22, "ops")
    );
    assert_eq!(
        bastion.key_path.as_deref(),
        Some(r"_ProfileDir_\keys\ops.ppk")
    );
    assert!(bastion.notes[0].contains("MobaXterm folder"));

    let db = named(&plan, "db1");
    assert_eq!(
        (db.folder.as_str(), db.port, db.key_path.as_ref()),
        ("Production/Databases", 2222, None)
    );
    let gw = &plan.profiles[db.jump.expect("its gateway")];
    assert_eq!(
        (gw.host.as_str(), gw.port, gw.user.as_str()),
        ("gw.example.net", 22, "ops")
    );

    assert_eq!(named(&plan, "router").protocol, Protocol::Telnet);
    let files = named(&plan, "files");
    assert_eq!(
        (files.protocol, files.logins.as_slice()),
        (Protocol::Ftp, &[Login::Anonymous][..])
    );
    assert_eq!(named(&plan, "backup").protocol, Protocol::Ssh);
    let rdp = named(&plan, "desktop");
    assert_eq!(
        (rdp.protocol, rdp.host.as_str(), rdp.port, rdp.user.as_str()),
        (Protocol::Rdp, "win.example.net", 3389, "ann")
    );
    assert!(
        rdp.logins.is_empty(),
        "the password is asked when connecting"
    );
    let vnc = named(&plan, "kiosk");
    assert_eq!(
        (vnc.protocol, vnc.port, vnc.user.as_str()),
        (Protocol::Vnc, 5901, "")
    );
    for p in [rdp, vnc] {
        p.to_profile("x".into(), None, None).validate().unwrap();
    }
    assert!(skipped(&plan, "xdm").contains("XDMCP"));
    assert!(skipped(&plan, "broken").contains("not a MobaXterm"));
    assert!(plan.notes[0].contains("not imported"));
    assert!(moba::parse(b"[Other]\na=b").is_err());
}

#[test]
fn duplicates_are_marked_and_repeats_folded() {
    let mut plan = config("Host a\n HostName h\nHost b\n HostName H\n", &[]);
    assert_eq!(plan.profiles.len(), 1);
    assert!(skipped(&plan, "b").contains("same server as"));
    let existing = plan.profiles[0].to_profile("p1".into(), None, None);
    plan.mark_duplicates(&[existing]);
    assert_eq!(plan.profiles[0].duplicate.as_deref(), Some("p1"));
}

#[test]
fn invalid_entries_are_skipped_not_planned() {
    let plan = config("Host -oProxyCommand=x\n", &[]);
    assert!(plan.profiles.is_empty());
    assert!(!plan.skipped.is_empty());
    let huge = vec![b'a'; MAX_FILE + 1];
    assert!(putty::parse(&huge).is_err());
    assert!(moba::parse(&huge).is_err());
    assert!(
        config(std::str::from_utf8(&huge).unwrap(), &[])
            .profiles
            .is_empty()
    );
}

#[test]
fn parsers_survive_garbage() {
    // A cheap stand-in for the fuzz targets: truncations and byte flips of every fixture.
    let ssh = b"Host a\n HostName %\nInclude \"\nProxyJump [::1\n".to_vec();
    for seed in [
        REG.as_bytes().to_vec(),
        MOBA.as_bytes().to_vec(),
        utf16le(REG),
        ssh,
    ] {
        for cut in (0..seed.len()).step_by(7) {
            let mut v = seed[..cut].to_vec();
            if let Some(b) = v.last_mut() {
                *b ^= 0xA5;
            }
            let _ = putty::parse(&v);
            let _ = moba::parse(&v);
            let env = Env {
                home: "/h",
                user: "u",
            };
            let _ = ssh_config::parse(&v, &env, &mut |_, _| vec![]);
        }
    }
}

#[test]
fn includes_are_read_from_disk_by_glob() {
    let dir = std::env::temp_dir().join(format!("terminax-include-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("conf.d/sub")).unwrap();
    for (name, body) in [
        ("conf.d/b.conf", "B"),
        ("conf.d/a.conf", "A"),
        ("conf.d/.hidden.conf", "H"),
        ("conf.d/c.txt", "C"),
    ] {
        std::fs::write(dir.join(name), body).unwrap();
    }
    let got = ssh_config::read_include(&format!("{}/conf.d/*.conf", dir.display()), MAX_FILE);
    let bodies: Vec<_> = got.iter().map(|(_, d)| d.as_slice()).collect();
    assert_eq!(bodies, [b"A", b"B"], "name order, no dot files, no folders");
    let one = ssh_config::read_include(&format!("{}/c?n*/c.txt", dir.display()), MAX_FILE);
    assert_eq!(one.len(), 1, "globs in a folder part too");
    assert!(ssh_config::read_include(&format!("{}/missing/*", dir.display()), MAX_FILE).is_empty());
    // The byte budget: reading stops at the first file past it, which shows one byte too many.
    let tight = ssh_config::read_include(&format!("{}/conf.d/*", dir.display()), 1);
    assert_eq!(
        tight.iter().map(|(_, d)| d.len()).collect::<Vec<_>>(),
        [1, 1]
    );
    let none = ssh_config::read_include(&format!("{}/conf.d/*", dir.display()), 0);
    assert_eq!(none.len(), 1);
    // Network and device paths are never opened.
    for p in [
        r"\\server\share\x",
        "//server/share/x",
        r"\\?\UNC\s\x",
        r"/\\s\x",
        r"\\.\pipe\x",
    ] {
        assert!(!local(p), "{p}");
        assert!(ssh_config::read_include(p, MAX_FILE).is_empty());
    }
    assert!(local("/home/ann/.ssh/config") && local(r"C:\Users\ann\key.ppk"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn huge_inputs_stay_quick_and_capped() {
    let started = std::time::Instant::now();
    let many: String = (0..100_000)
        .map(|i| format!("Host h{i}\n HostName 10.0.{}.{}\n", i / 250, i % 250))
        .collect();
    let plan = config(&many, &[]);
    assert_eq!(plan.profiles.len(), 1000);
    assert!(
        plan.notes
            .iter()
            .any(|n| n.contains("first part") || n.contains("1000"))
    );
    let mut moba = String::from("[Bookmarks]\n");
    moba.extend((0..120_000).map(|i| format!("s{i}=#109#0%h{i}%22%u%\n")));
    let plan = moba::parse(moba.as_bytes()).unwrap();
    assert_eq!(plan.profiles.len(), MAX_ENTRIES);
    // One Host line naming thousands of servers, under a block applied to them all.
    let wide = format!(
        "Host *\n User x\nHost {}\n",
        (0..20_000)
            .map(|i| format!("n{i}"))
            .collect::<Vec<_>>()
            .join(" ")
    );
    assert!(config(&wide, &[]).profiles.len() <= 1000);
    assert!(
        started.elapsed().as_secs() < 10,
        "took {:?}",
        started.elapsed()
    );
}

#[test]
fn a_proxy_command_is_never_imported_and_says_so() {
    let plan = config(
        "Host a\n HostName h\n ProxyCommand nc -X 5 %h %p\nHost b\n HostName k\n ProxyCommand none\n",
        &[],
    );
    let a = named(&plan, "a");
    assert_eq!(a.route, crate::profile::Route::Direct);
    assert!(
        a.notes
            .iter()
            .any(|n| n.contains("ProxyCommand is not imported")),
        "{:?}",
        a.notes
    );
    assert!(named(&plan, "b").notes.is_empty(), "`none` is no command");
}
