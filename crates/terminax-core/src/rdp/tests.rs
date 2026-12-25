//! RDP against an in-process IronRDP server with NLA (CredSSP) and a fresh self-signed
//! certificate: trust on first use, a changed certificate, the password, the desktop and input.

use std::num::{NonZeroU16, NonZeroUsize};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use ironrdp_cliprdr::backend::{ClipboardMessage, CliprdrBackendFactory};
use ironrdp_server::{
    BitmapUpdate, CliprdrServerFactory, Credentials as ServerCredentials,
    DesktopSize as ServerSize, DisplayContext, DisplayUpdate, KeyboardEvent, MouseEvent,
    PixelFormat as ServerFormat, RdpServer, RdpServerDisplay, RdpServerDisplayUpdates,
    RdpServerInputHandler, ServerEvent, ServerEventSender, ServerResult, TlsIdentityCtx,
};
use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use tokio::net::TcpListener;

use super::*;

const W: u16 = 256;
const H: u16 = 192;
/// The desktop's colour, as R, G, B.
const COLOUR: [u8; 3] = [0x20, 0x80, 0xC0];

#[derive(Clone, Default)]
struct Desk {
    events: Arc<Mutex<Vec<String>>>,
    /// Resize to this after the first frame, once.
    resize: Option<(u16, u16)>,
    displays: Arc<AtomicUsize>,
}

impl RdpServerInputHandler for Desk {
    fn keyboard(&mut self, e: KeyboardEvent) {
        self.events.lock().unwrap().push(format!("{e:?}"));
    }
    fn mouse(&mut self, e: MouseEvent) {
        self.events.lock().unwrap().push(format!("{e:?}"));
    }
}

struct Paint {
    sent: bool,
    resize: Option<(u16, u16)>,
}

#[async_trait::async_trait]
impl RdpServerDisplayUpdates for Paint {
    async fn next_update(&mut self) -> ServerResult<Option<DisplayUpdate>> {
        if self.sent {
            if let Some((width, height)) = self.resize.take() {
                return Ok(Some(DisplayUpdate::Resize(ServerSize { width, height })));
            }
            std::future::pending::<()>().await;
        }
        self.sent = true;
        let [r, g, b] = COLOUR;
        let px = [b, g, r, 0xFF].repeat(usize::from(W) * usize::from(H));
        Ok(Some(DisplayUpdate::Bitmap(BitmapUpdate {
            x: 0,
            y: 0,
            width: NonZeroU16::new(W).unwrap(),
            height: NonZeroU16::new(H).unwrap(),
            format: ServerFormat::BgrA32,
            data: px.into(),
            stride: NonZeroUsize::new(usize::from(W) * 4).unwrap(),
        })))
    }
}

#[async_trait::async_trait]
impl RdpServerDisplay for Desk {
    async fn size(&mut self) -> ServerSize {
        ServerSize {
            width: W,
            height: H,
        }
    }
    async fn updates(
        &mut self,
        _: DisplayContext,
    ) -> ServerResult<Box<dyn RdpServerDisplayUpdates>> {
        let first = self.displays.fetch_add(1, Ordering::SeqCst) == 0;
        Ok(Box::new(Paint {
            sent: false,
            resize: self.resize.filter(|_| first),
        }))
    }
}

/// The server's clipboard: offers `OFFER` once the channel is up, and keeps what the client copies.
#[derive(Clone, Debug, Default)]
struct ServerClip {
    got: Arc<Mutex<Option<String>>>,
    tx: Arc<Mutex<Option<mpsc::UnboundedSender<ServerEvent>>>>,
}

const OFFER: &str = "from the server ✓";

impl ServerClip {
    fn send(&self, m: ClipboardMessage) {
        if let Some(tx) = &*self.tx.lock().unwrap() {
            let _ = tx.send(ServerEvent::Clipboard(m));
        }
    }
}

impl CliprdrBackendFactory for ServerClip {
    fn build_cliprdr_backend(&self) -> Box<dyn CliprdrBackend> {
        Box::new(ServerClipBackend(self.clone()))
    }
}

impl ServerEventSender for ServerClip {
    fn set_sender(&mut self, sender: mpsc::UnboundedSender<ServerEvent>) {
        *self.tx.lock().unwrap() = Some(sender);
    }
}

impl CliprdrServerFactory for ServerClip {}

#[derive(Debug)]
struct ServerClipBackend(ServerClip);

ironrdp_core::impl_as_any!(ServerClipBackend);

impl CliprdrBackend for ServerClipBackend {
    fn temporary_directory(&self) -> &str {
        ""
    }
    fn client_capabilities(&self) -> ClipboardGeneralCapabilityFlags {
        ClipboardGeneralCapabilityFlags::empty()
    }
    fn on_ready(&mut self) {
        let f = ClipboardFormat::new(ClipboardFormatId::CF_UNICODETEXT);
        self.0.send(ClipboardMessage::SendInitiateCopy(vec![f]));
    }
    fn on_request_format_list(&mut self) {}
    fn on_process_negotiated_capabilities(&mut self, _: ClipboardGeneralCapabilityFlags) {}
    fn on_remote_copy(&mut self, formats: &[ClipboardFormat]) {
        if formats
            .iter()
            .any(|f| f.id() == ClipboardFormatId::CF_UNICODETEXT)
        {
            self.0.send(ClipboardMessage::SendInitiatePaste(
                ClipboardFormatId::CF_UNICODETEXT,
            ));
        }
    }
    fn on_format_data_request(&mut self, _: FormatDataRequest) {
        let r = OwnedFormatDataResponse::new_data(utf16_bytes(OFFER));
        self.0.send(ClipboardMessage::SendFormatData(r));
    }
    fn on_format_data_response(&mut self, r: FormatDataResponse<'_>) {
        *self.0.got.lock().unwrap() = Some(utf16_text(r.data()));
    }
    fn on_file_contents_request(&mut self, _: FileContentsRequest) {}
    fn on_file_contents_response(&mut self, _: FileContentsResponse<'_>) {}
    fn on_lock(&mut self, _: LockDataId) {}
    fn on_unlock(&mut self, _: LockDataId) {}
}

struct Server {
    port: u16,
    desk: Desk,
    clip: ServerClip,
}

/// A server for `user`/`password` on a free port; it serves every connection made to it.
fn server(user: &str, password: &str) -> Server {
    server_with(user, password, None, true)
}

/// `hybrid` false: TLS only, no NLA.
fn server_with(user: &str, password: &str, resize: Option<(u16, u16)>, hybrid: bool) -> Server {
    let key = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
    let der = key.cert.der().clone();
    let pub_key = {
        use x509_cert::der::Decode as _;
        let c = x509_cert::Certificate::from_der(&der).unwrap();
        c.tbs_certificate()
            .subject_public_key_info()
            .subject_public_key
            .as_bytes()
            .unwrap()
            .to_vec()
    };
    let identity = TlsIdentityCtx {
        certs: vec![der],
        priv_key: PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.signing_key.serialize_der())),
        pub_key,
    };
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    l.set_nonblocking(true).unwrap();
    let port = l.local_addr().unwrap().port();
    let desk = Desk {
        resize,
        ..Desk::default()
    };
    let clip = ServerClip::default();
    let (d, c, user, password) = (
        desk.clone(),
        clip.clone(),
        user.to_owned(),
        password.to_owned(),
    );
    // IronRDP's server is not Send: it runs on a thread of its own.
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let local = tokio::task::LocalSet::new();
        local.block_on(&rt, async move {
            let l = TcpListener::from_std(l).unwrap();
            loop {
                let (s, _) = l.accept().await.unwrap();
                let acceptor = identity.make_acceptor().unwrap();
                let b = RdpServer::builder().with_addr(([127, 0, 0, 1], port));
                let b = if hybrid {
                    b.with_hybrid(acceptor, identity.pub_key.clone())
                } else {
                    b.with_tls(acceptor)
                };
                let mut srv = b
                    .with_input_handler(d.clone())
                    .with_display_handler(d.clone())
                    .with_cliprdr_factory(Some(Box::new(c.clone())))
                    .build();
                srv.set_credentials(Some(ServerCredentials {
                    username: user.clone(),
                    password: password.clone(),
                    domain: None,
                }));
                tokio::task::spawn_local(async move {
                    let _ = srv.run_connection(s).await;
                });
            }
        });
    });
    Server { port, desk, clip }
}

struct Run {
    updates: Arc<Mutex<Vec<Update>>>,
    connected: Result<Connected, Failure>,
    prompts: Arc<AtomicUsize>,
}

fn run(port: u16, known: Option<String>, password: Option<&str>, typed: &'static str) -> Run {
    run_via(Via::Direct, port, known, password, typed)
}

fn run_via(
    via: Via,
    port: u16,
    known: Option<String>,
    password: Option<&str>,
    typed: &'static str,
) -> Run {
    let prompts = Arc::new(AtomicUsize::new(0));
    let p = prompts.clone();
    let prompter: Prompter = Arc::new(move |_| {
        p.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            Some(Answer {
                values: vec![Zeroizing::new(typed.into())],
                save: true,
            })
        })
    });
    let updates = Arc::new(Mutex::new(Vec::new()));
    let u = updates.clone();
    let opts = Options {
        via,
        host: "127.0.0.1".into(),
        port,
        user: "alice".into(),
        domain: None,
        password: password.map(|p| Zeroizing::new(p.into())),
        prompter,
        offer_save: true,
        known,
        nla: true,
        clipboard: true,
        width: W,
        height: H,
    };
    let connected = runtime().block_on(connect(opts, move |up| u.lock().unwrap().push(up)));
    Run {
        updates,
        connected,
        prompts,
    }
}

/// The certificate's Known Host key, from the first contact's question.
fn trust(port: u16) -> String {
    match run(port, None, Some("wonderland"), "").connected {
        Err(Failure::UnknownHost { key, key_type, .. }) => {
            assert_eq!(key_type, "TLS certificate");
            key
        }
        r => panic!("an unknown certificate must be asked about: {:?}", r.err()),
    }
}

fn wait(mut until: impl FnMut() -> bool) {
    for _ in 0..500 {
        if until() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out");
}

#[test]
fn keys_have_their_set_one_scancodes() {
    assert_eq!(scancode("KeyA"), Some(0x1E));
    assert_eq!(scancode("Enter"), Some(0x1C));
    assert_eq!(scancode("NumpadEnter"), Some(0xE01C));
    assert_eq!(scancode("ArrowUp"), Some(0xE048));
    assert_eq!(scancode("MetaLeft"), Some(0xE05B));
    assert_eq!(scancode("Fn"), None);
    let cad = operations(&Input::CtrlAltDel);
    assert_eq!(cad.len(), 6, "three presses, three releases");
    assert!(matches!(cad[2], Operation::KeyPressed(k) if k == key(0xE053)));
    assert!(matches!(cad[5], Operation::KeyReleased(k) if k == key(0x1D)));
}

#[test]
fn a_desktop_size_that_is_not_a_screen_is_refused() {
    let size = |width, height| DesktopSize { width, height };
    assert_eq!(screen(size(1920, 1080)), Ok((1920, 1080)));
    for (w, h) in [(0, 768), (1024, 0), (u16::MAX, u16::MAX)] {
        assert!(screen(size(w, h)).is_err(), "{w}x{h}");
    }
}

#[test]
fn clipboard_text_is_utf16_up_to_the_nul() {
    let b = utf16_bytes("héllo 😀");
    assert_eq!(&b[b.len() - 2..], [0, 0]);
    assert_eq!(utf16_text(&b), "héllo 😀");
    let mut tail = utf16_bytes("ab");
    tail.extend(utf16_bytes("ignored"));
    assert_eq!(utf16_text(&tail), "ab");
    assert_eq!(
        utf16_text(&[0x41, 0x00, 0x42]),
        "A",
        "an odd byte is dropped"
    );
}

#[test]
fn a_trusted_certificate_logs_in_and_the_desktop_arrives() {
    let srv = server("alice", "wonderland");
    let known = trust(srv.port);
    let r = run(srv.port, Some(known), Some("wonderland"), "");
    let c = r.connected.unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!((c.width, c.height), (W, H));
    assert_eq!(
        r.prompts.load(Ordering::SeqCst),
        0,
        "the saved password is used"
    );
    assert!(c.save.is_none());
    wait(|| {
        r.updates
            .lock()
            .unwrap()
            .iter()
            .any(|u| matches!(u, Update::Frame { .. }))
    });
    {
        let u = r.updates.lock().unwrap();
        assert_eq!(u[0], Update::Resize { w: W, h: H });
        let Some(Update::Frame { x, y, w, h, rgba }) =
            u.iter().find(|u| matches!(u, Update::Frame { .. }))
        else {
            unreachable!()
        };
        assert!(x + w <= W && y + h <= H);
        assert_eq!(rgba.len(), usize::from(*w) * usize::from(*h) * 4);
        let px = &rgba[rgba.len() / 2 / 4 * 4..][..4];
        for (got, want) in px.iter().zip(COLOUR) {
            assert!(got.abs_diff(want) <= 8, "{px:?} is not {COLOUR:?}");
        }
        assert_eq!(px[3], 255);
    }

    c.session.send(Input::Key {
        code: "KeyA".into(),
        key: "a".into(),
        down: true,
    });
    c.session.send(Input::Key {
        code: "KeyA".into(),
        key: "a".into(),
        down: false,
    });
    c.session.send(Input::Move { x: 10, y: 20 });
    c.session.send(Input::Button {
        button: 2,
        down: true,
    });
    c.session.send(Input::ReleaseAll);
    let events = srv.desk.events.clone();
    wait(|| {
        events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e.contains("Right"))
            .count()
            >= 2
    });
    let e = events.lock().unwrap().join("\n");
    assert!(e.contains("Pressed { code: 30, extended: false"), "{e}");
    assert!(e.contains("Released { code: 30, extended: false"), "{e}");
    assert!(e.contains("Move { x: 10, y: 20 }"), "{e}");
    assert!(
        e.contains("pressed: true") && e.contains("pressed: false"),
        "released on blur: {e}"
    );

    c.session.close();
    wait(|| {
        r.updates
            .lock()
            .unwrap()
            .iter()
            .any(|u| matches!(u, Update::End(_)))
    });
    assert!(
        r.updates.lock().unwrap().contains(&Update::End(None)),
        "closing is not an error"
    );
}

#[test]
fn a_changed_certificate_is_refused() {
    let srv = server("alice", "wonderland");
    let r = run(
        srv.port,
        Some(format!("{}{}", crate::ssh::TLS_PREFIX, "00".repeat(32))),
        Some("wonderland"),
        "",
    );
    assert!(
        matches!(r.connected, Err(Failure::ChangedHost { ref key_type, .. }) if key_type == "TLS certificate"),
        "{:?}",
        r.connected.err()
    );
}

#[test]
fn a_wrong_password_is_an_authentication_failure_after_asking() {
    let srv = server("alice", "wonderland");
    let known = trust(srv.port);
    let r = run(srv.port, Some(known), Some("nope"), "still wrong");
    assert!(
        matches!(r.connected, Err(Failure::AuthFailed { .. })),
        "{:?}",
        r.connected.err()
    );
    assert_eq!(
        r.prompts.load(Ordering::SeqCst),
        2,
        "asked again after each refusal"
    );
}

#[test]
fn a_typed_password_is_offered_for_saving() {
    let srv = server("alice", "wonderland");
    let known = trust(srv.port);
    let r = run(srv.port, Some(known), None, "wonderland");
    let c = r.connected.unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(r.prompts.load(Ordering::SeqCst), 1);
    assert_eq!(c.save.as_deref().map(String::as_str), Some("wonderland"));
}

#[test]
fn clipboard_text_goes_both_ways() {
    let srv = server("alice", "wonderland");
    let known = trust(srv.port);
    let r = run(srv.port, Some(known), Some("wonderland"), "");
    let c = r.connected.unwrap_or_else(|e| panic!("{e:?}"));
    let want = Update::Clipboard(OFFER.into());
    wait(|| r.updates.lock().unwrap().contains(&want));
    c.session.send(Input::Clipboard {
        text: "from the client é".into(),
    });
    let got = srv.clip.got.clone();
    wait(|| got.lock().unwrap().is_some());
    assert_eq!(got.lock().unwrap().as_deref(), Some("from the client é"));
}

#[test]
fn a_server_resize_reactivates_at_the_new_size() {
    let srv = server_with("alice", "wonderland", Some((320, 240)), true);
    let known = trust(srv.port);
    let r = run(srv.port, Some(known), Some("wonderland"), "");
    let c = r.connected.unwrap_or_else(|e| panic!("{e:?}"));
    let resized = Update::Resize { w: 320, h: 240 };
    let seen = |u: &[Update]| {
        u.iter()
            .position(|x| *x == resized)
            .is_some_and(|i| u[i..].iter().any(|x| matches!(x, Update::Frame { .. })))
    };
    // Each frame is acked, as the Pane does once it has drawn it.
    wait(|| {
        c.session.ack();
        seen(&r.updates.lock().unwrap())
    });
    assert_eq!(
        srv.desk.displays.load(Ordering::SeqCst),
        2,
        "a new display after reactivation"
    );
}

#[test]
fn nla_is_never_given_up_for_plain_tls() {
    let srv = server_with("alice", "wonderland", None, false);
    let r = run(srv.port, None, Some("wonderland"), "");
    match r.connected {
        Err(Failure::Other { reason }) => assert!(reason.contains("NLA"), "{reason}"),
        r => panic!("a server without NLA must be refused: {:?}", r.err()),
    }
}

#[test]
fn clipboard_data_past_the_cap_is_cut() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut b = ClipBackend(tx);
    assert_eq!(b.max_message_size(), Some(MAX_CLIP_BYTES));
    let big = vec![b'a'; MAX_CLIP_BYTES + 10];
    b.on_format_data_response(FormatDataResponse::new_data(&big[..]));
    let Ok(Clip::Data(d)) = rx.try_recv() else {
        panic!("no data")
    };
    assert_eq!(d.len(), MAX_CLIP_BYTES);
}

#[test]
fn a_desktop_behind_a_jump_host_logs_in_through_the_tunnel() {
    use crate::profile::Login;
    use crate::ssh::fixture::{self, PASSWORD, USER};
    use crate::ssh::{Hop, KnownHost, Target, openssh_line};
    let srv = server("alice", "wonderland");
    let known = trust(srv.port);
    let jump = fixture::start(93);
    let hop = Hop {
        target: Target {
            host: "127.0.0.1".into(),
            port: jump.addr.port(),
            user: USER.into(),
        },
        known: Some(KnownHost {
            host: "127.0.0.1".into(),
            port: jump.addr.port(),
            key: openssh_line(&jump.key),
        }),
        methods: vec![Login::Password],
        password: Some(Zeroizing::new(PASSWORD.into())),
        key: None,
    };
    let no: Prompter = Arc::new(|_| Box::pin(async { None }));
    let (t, _) = runtime()
        .block_on(crate::ssh::jump_chain(Via::Direct, vec![hop], no, |_| {}))
        .unwrap();
    let r = run_via(Via::Ssh(t), srv.port, Some(known), Some("wonderland"), "");
    let c = r.connected.unwrap_or_else(|e| panic!("{e:?}"));
    wait(|| {
        r.updates
            .lock()
            .unwrap()
            .iter()
            .any(|u| matches!(u, Update::Frame { .. }))
    });
    assert_eq!(
        *jump.seen.forwards.lock().unwrap(),
        [format!("127.0.0.1:{}", srv.port)],
        "the Jump Host carried the connection"
    );
    c.session.close();
}
