//! Desktop interop (M7-08): `terminax-core` against TigerVNC and xrdp in containers. Run with
//! `scripts/conformance/desktop-interop.sh`; without `TERMINAX_INTEROP` each test returns at once.

use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use terminax_core::desktop::{Desktop, Input};
use terminax_core::net::Via;
use terminax_core::ssh::{self, Failure, Prompter};
use terminax_core::vnc::Update;
use terminax_core::{rdp, vnc};
use zeroize::Zeroizing;

fn enabled() -> bool {
    let on = std::env::var_os("TERMINAX_INTEROP").is_some();
    if !on {
        eprintln!("skipped: run scripts/conformance/desktop-interop.sh");
    }
    on
}

fn no_prompts() -> Prompter {
    Arc::new(|_| Box::pin(async { None }))
}

/// The desktop as drawn so far.
#[derive(Default)]
struct Screen {
    w: usize,
    h: usize,
    rgba: Vec<u8>,
}

impl Screen {
    fn apply(&mut self, u: &Update) {
        match u {
            Update::Resize { w, h } => {
                (self.w, self.h) = (*w as usize, *h as usize);
                self.rgba = vec![0; self.w * self.h * 4];
            }
            Update::Frame { x, y, w, h, rgba } => {
                let (x, y, w) = (*x as usize, *y as usize, *w as usize);
                for row in 0..*h as usize {
                    let at = ((y + row) * self.w + x) * 4;
                    if let Some(dst) = self.rgba.get_mut(at..at + w * 4) {
                        dst.copy_from_slice(&rgba[row * w * 4..(row + 1) * w * 4]);
                    }
                }
            }
            _ => {}
        }
    }

    fn centre(&self) -> [u8; 3] {
        let at = (self.h / 2 * self.w + self.w / 2) * 4;
        self.rgba
            .get(at..at + 3)
            .map_or([0; 3], |p| [p[0], p[1], p[2]])
    }
}

type Watch = (Arc<Mutex<Screen>>, Receiver<Update>);

fn watch() -> (Watch, impl Fn(Update) + Send + Sync + 'static) {
    let screen = Arc::new(Mutex::new(Screen::default()));
    let (tx, rx) = mpsc::channel();
    let s = screen.clone();
    let tx = Mutex::new(tx);
    ((screen, rx), move |u: Update| {
        s.lock().unwrap().apply(&u);
        let _ = tx.lock().unwrap().send(u);
    })
}

/// Acks each update until the centre of the desktop shows about `rgb`.
fn until_colour(d: &Desktop, (screen, rx): &Watch, rgb: [u8; 3], secs: u64) {
    let end = Instant::now() + Duration::from_secs(secs);
    // Codecs may round a channel by a step or two.
    let near = |c: [u8; 3]| c.iter().zip(rgb).all(|(a, b)| a.abs_diff(b) <= 8);
    while !near(screen.lock().unwrap().centre()) {
        match rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
            Ok(Update::Done) => d.ack(),
            Ok(Update::End(why)) => panic!("ended: {why:?}"),
            Ok(_) => {}
            Err(_) => panic!(
                "centre never turned {rgb:?} in {secs} s: it is {:?}",
                screen.lock().unwrap().centre()
            ),
        }
    }
}

fn vnc_opts(password: &str) -> vnc::Options {
    vnc::Options {
        via: Via::Direct,
        host: "127.0.0.1".into(),
        port: 5901,
        password: Some(Zeroizing::new(password.into())),
        prompter: no_prompts(),
        offer_save: false,
        view_only: false,
        clipboard: true,
    }
}

#[test]
fn vnc_logs_in_draws_and_takes_input() {
    if !enabled() {
        return;
    }
    let (w, on) = watch();
    let c = ssh::runtime()
        .block_on(vnc::connect(vnc_opts("interop1"), on))
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!((c.width, c.height), (800, 600));
    w.0.lock()
        .unwrap()
        .apply(&Update::Resize { w: 800, h: 600 });
    let d = Desktop::Vnc(c.session);
    until_colour(&d, &w, [255, 0, 0], 20);
    // Input reaches a real server without it hanging up.
    for i in [
        Input::Move { x: 10, y: 10 },
        Input::Button {
            button: 0,
            down: true,
        },
        Input::Button {
            button: 0,
            down: false,
        },
        Input::Text { text: "hi".into() },
        Input::Clipboard {
            text: "from terminax".into(),
        },
        Input::ReleaseAll,
    ] {
        d.send(i);
    }
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        !w.1.try_iter().any(|u| matches!(u, Update::End(_))),
        "the server hung up after input"
    );
    d.close();
}

#[test]
fn vnc_wrong_password_is_an_authentication_failure() {
    if !enabled() {
        return;
    }
    // A refused saved password asks again; typing wrong each time ends it.
    let asked = Arc::new(Mutex::new(0));
    let n = asked.clone();
    let wrong: Prompter = Arc::new(move |_| {
        *n.lock().unwrap() += 1;
        Box::pin(async {
            Some(ssh::Answer {
                values: vec![Zeroizing::new("wrong-pw".into())],
                save: false,
            })
        })
    });
    let (_, on) = watch();
    let r = ssh::runtime().block_on(vnc::connect(
        vnc::Options {
            prompter: wrong,
            ..vnc_opts("wrong-pw")
        },
        on,
    ));
    assert!(
        matches!(r, Err(Failure::AuthFailed { .. })),
        "{:?}",
        r.err()
    );
    assert!(*asked.lock().unwrap() >= 1, "never asked");
}

fn rdp_opts(known: Option<String>) -> rdp::Options {
    rdp::Options {
        via: Via::Direct,
        host: "127.0.0.1".into(),
        port: 3390,
        user: "alice".into(),
        domain: None,
        password: Some(Zeroizing::new("interop-pw".into())),
        prompter: no_prompts(),
        offer_save: false,
        known,
        // xrdp has no CredSSP: TLS, with the password sent for its auto-logon.
        nla: false,
        clipboard: true,
        width: 1024,
        height: 768,
    }
}

#[test]
fn rdp_trusts_the_certificate_then_logs_in_and_draws() {
    if !enabled() {
        return;
    }
    // First contact: the certificate is unknown, and nothing is sent before it is trusted.
    let (_, on) = watch();
    let key = match ssh::runtime().block_on(rdp::connect(rdp_opts(None), on)) {
        Err(Failure::UnknownHost { key, .. }) => key,
        other => panic!("expected an unknown certificate, got {:?}", other.err()),
    };
    let (w, on) = watch();
    let c = ssh::runtime()
        .block_on(rdp::connect(rdp_opts(Some(key)), on))
        .unwrap_or_else(|e| panic!("{e:?}"));
    w.0.lock().unwrap().apply(&Update::Resize {
        w: c.width,
        h: c.height,
    });
    let d = Desktop::Rdp(c.session);
    // Xorg starts the user's session, which paints the root window green.
    until_colour(&d, &w, [0, 255, 0], 60);
    d.send(Input::Key {
        code: "KeyA".into(),
        key: "a".into(),
        down: true,
    });
    d.send(Input::ReleaseAll);
    d.send(Input::Move { x: 20, y: 20 });
    for down in [true, false] {
        d.send(Input::Button { button: 0, down });
    }
    // The display control channel: the server redraws at the Pane's new size.
    d.send(Input::Resize { w: 800, h: 600 });
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        match w
            .1
            .recv_timeout(end.saturating_duration_since(Instant::now()))
        {
            Ok(Update::Resize { w, h }) => {
                assert_eq!((w, h), (800, 600));
                break;
            }
            Ok(Update::Done) => d.ack(),
            Ok(Update::End(why)) => panic!("ended after input: {why:?}"),
            Ok(_) => {}
            Err(_) => panic!("no resize within 20 s"),
        }
    }
    d.close();
}

#[test]
fn rdp_changed_certificate_is_refused() {
    if !enabled() {
        return;
    }
    let (_, on) = watch();
    let known = format!("tls-sha256 {}", "00".repeat(32));
    let r = ssh::runtime().block_on(rdp::connect(rdp_opts(Some(known)), on));
    assert!(
        matches!(r, Err(Failure::ChangedHost { .. })),
        "{:?}",
        r.err()
    );
}
