use std::io::Write;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use flate2::Compression;
use flate2::write::ZlibEncoder;
use tokio::net::{TcpListener, TcpStream};

use super::*;

#[test]
fn the_vnc_response_matches_des_with_reversed_key_bits() {
    let challenge: [u8; 16] = std::array::from_fn(|i| i as u8);
    // openssl enc -des-ecb -nopad -K cea6c64ea62e0000 (the reversed bits of "secret")
    let want = [
        0xee, 0x22, 0x53, 0x9f, 0x33, 0xa5, 0x98, 0x3e, 0xc1, 0x2f, 0x9c, 0x2e, 0xdb, 0xc9, 0x95,
        0xdd,
    ];
    assert_eq!(vnc_response(&challenge, "secret"), want);
    assert_eq!(
        vnc_response(&challenge, "secret"),
        vnc_response(&challenge, "secret\0"),
        "padded with zeros"
    );
    assert_eq!(
        vnc_response(&challenge, "12345678"),
        vnc_response(&challenge, "123456789"),
        "8 characters at most"
    );
}

const W: u16 = 64;
const H: u16 = 48;

/// Plays one server login: version, VNC authentication with `password`, ServerInit; returns
/// whether the client's response was right. Reads the client's setup messages too.
async fn login(s: &mut TcpStream, password: &str) -> bool {
    s.write_all(b"RFB 003.008\n").await.unwrap();
    let mut v = [0u8; 12];
    s.read_exact(&mut v).await.unwrap();
    assert_eq!(&v, b"RFB 003.008\n");
    s.write_all(&[1, 2]).await.unwrap();
    assert_eq!(s.read_u8().await.unwrap(), 2);
    let challenge = [9u8; 16];
    s.write_all(&challenge).await.unwrap();
    let mut resp = [0u8; 16];
    s.read_exact(&mut resp).await.unwrap();
    if resp != vnc_response(&challenge, password) {
        s.write_u32(1).await.unwrap();
        s.write_u32(14).await.unwrap();
        s.write_all(b"Wrong password").await.unwrap();
        return false;
    }
    s.write_u32(0).await.unwrap();
    assert_eq!(s.read_u8().await.unwrap(), 1, "shared");
    s.write_u16(W).await.unwrap();
    s.write_u16(H).await.unwrap();
    s.write_all(&[0; 16]).await.unwrap();
    s.write_u32(4).await.unwrap();
    s.write_all(b"desk").await.unwrap();
    // SetPixelFormat (20), SetEncodings (4 + 7*4), FramebufferUpdateRequest (10).
    let mut setup = [0u8; 20 + 4 + 28 + 10];
    s.read_exact(&mut setup).await.unwrap();
    assert_eq!(&setup[..8], &[0, 0, 0, 0, 32, 24, 0, 1]);
    assert_eq!(setup[20], 2);
    assert_eq!(
        &setup[52..54],
        &[3, 0],
        "a full, not incremental, first request"
    );
    true
}

struct Run {
    updates: Arc<Mutex<Vec<Update>>>,
    connected: Result<Connected, Failure>,
    prompts: Arc<AtomicUsize>,
}

fn run<F, Fut>(password: Option<&str>, typed: &'static str, server: F) -> Run
where
    F: FnOnce(TcpStream) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()> + Send,
{
    let mut server = Some(server);
    run_n(password, typed, 1, move |s| server.take().unwrap()(s))
}

/// `conns` connections to the fake server, each served in turn (a refused password reconnects).
fn run_n<F, Fut>(password: Option<&str>, typed: &'static str, conns: usize, mut server: F) -> Run
where
    F: FnMut(TcpStream) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()> + Send,
{
    let l = runtime()
        .block_on(TcpListener::bind("127.0.0.1:0"))
        .unwrap();
    let port = l.local_addr().unwrap().port();
    runtime().spawn(async move {
        for _ in 0..conns {
            let s = l.accept().await.unwrap().0;
            server(s).await;
        }
    });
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
        via: Via::Direct,
        host: "127.0.0.1".into(),
        port,
        password: password.map(|p| Zeroizing::new(p.into())),
        prompter,
        offer_save: true,
        view_only: false,
        clipboard: true,
    };
    let connected = runtime().block_on(connect(opts, move |up| u.lock().unwrap().push(up)));
    Run {
        updates,
        connected,
        prompts,
    }
}

fn wait_for(updates: &Mutex<Vec<Update>>, n_done: usize) -> Vec<Update> {
    for _ in 0..200 {
        {
            let u = updates.lock().unwrap();
            if u.iter()
                .filter(|x| matches!(x, Update::Done | Update::End(_)))
                .count()
                >= n_done
            {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    std::mem::take(&mut *updates.lock().unwrap())
}

fn header(n: u16) -> Vec<u8> {
    let mut v = vec![0, 0];
    v.extend_from_slice(&n.to_be_bytes());
    v
}

fn rect(x: u16, y: u16, w: u16, h: u16, enc: i32) -> Vec<u8> {
    let mut v = Vec::new();
    for n in [x, y, w, h] {
        v.extend_from_slice(&n.to_be_bytes());
    }
    v.extend_from_slice(&enc.to_be_bytes());
    v
}

fn zlib(d: &[u8]) -> Vec<u8> {
    let mut e = ZlibEncoder::new(Vec::new(), Compression::default());
    e.write_all(d).unwrap();
    e.flush().unwrap();
    e.finish().unwrap()
}

fn frame(u: &[Update], i: usize) -> (u16, u16, u16, u16, &[u8]) {
    match u
        .iter()
        .filter(|x| matches!(x, Update::Frame { .. }))
        .nth(i)
        .unwrap()
    {
        Update::Frame { x, y, w, h, rgba } => (*x, *y, *w, *h, rgba),
        _ => unreachable!(),
    }
}

#[test]
fn a_saved_password_logs_in_and_every_encoding_draws() {
    let r = run(Some("secret"), "unused", |mut s| async move {
        assert!(login(&mut s, "secret").await);
        let mut m = header(7);
        // Raw 2×1: red, green.
        m.extend(rect(0, 0, 2, 1, decode::RAW));
        m.extend([255, 0, 0, 0, 0, 255, 0, 0]);
        // CopyRect: (0,0) 2×1 to (10,10).
        m.extend(rect(10, 10, 2, 1, decode::COPY_RECT));
        m.extend([0, 0, 0, 0]);
        // RRE 4×4 blue with one white 1×1 at (1,1).
        m.extend(rect(20, 0, 4, 4, decode::RRE));
        m.extend(1u32.to_be_bytes());
        m.extend([0, 0, 255, 0]);
        m.extend([255, 255, 255, 0, 0, 1, 0, 1, 0, 1, 0, 1]);
        // Hextile one tile 3×2: background grey, one foreground subrect 1×1 at (2,1).
        m.extend(rect(30, 0, 3, 2, decode::HEXTILE));
        m.extend([2 | 4 | 8, 9, 9, 9, 0, 7, 7, 7, 0, 1, 0x21, 0x00]);
        // ZRLE 2×2 solid tile then nothing more.
        m.extend(rect(40, 0, 2, 2, decode::ZRLE));
        let z = zlib(&[1, 10, 20, 30]);
        m.extend((z.len() as u32).to_be_bytes());
        m.extend(z);
        // Tight fill 2×2.
        m.extend(rect(50, 0, 2, 2, decode::TIGHT));
        m.extend([0x80, 1, 2, 3]);
        // Tight basic, palette of 2, 4×1 bits 1010 (uncompressed: under 12 bytes).
        m.extend(rect(50, 10, 4, 1, decode::TIGHT));
        m.extend([0x40, 1, 1, 0, 0, 0, 255, 255, 255, 0b1010_0000]);
        s.write_all(&m).await.unwrap();
        // The next (incremental) request comes only after the ack.
        let mut req = [0u8; 10];
        s.read_exact(&mut req).await.unwrap();
        assert_eq!(req[..2], [3, 1]);
        // A resize, then the end.
        let mut m = header(1);
        m.extend(rect(0, 0, 100, 50, decode::DESKTOP_SIZE));
        s.write_all(&m).await.unwrap();
        s.read_exact(&mut req).await.unwrap();
    });
    let c = r.connected.unwrap();
    assert_eq!((c.name.as_str(), c.width, c.height), ("desk", W, H));
    assert_eq!(
        r.prompts.load(Ordering::SeqCst),
        0,
        "the saved password needed no prompt"
    );
    let u = wait_for(&r.updates, 1);
    assert_eq!(u[0], Update::Resize { w: W, h: H });
    assert_eq!(
        frame(&u, 0),
        (0, 0, 2, 1, &[255, 0, 0, 255, 0, 255, 0, 255][..])
    );
    assert_eq!(
        frame(&u, 1).4,
        &[255, 0, 0, 255, 0, 255, 0, 255][..],
        "copied"
    );
    let rre = frame(&u, 2).4;
    assert_eq!(&rre[..4], &[0, 0, 255, 255]);
    assert_eq!(&rre[(4 + 1) * 4..(4 + 1) * 4 + 4], &[255, 255, 255, 255]);
    let hex = frame(&u, 3).4;
    assert_eq!(&hex[..4], &[9, 9, 9, 255]);
    assert_eq!(&hex[(3 + 2) * 4..(3 + 2) * 4 + 4], &[7, 7, 7, 255]);
    assert_eq!(frame(&u, 4).4, &[10, 20, 30, 255].repeat(4)[..]);
    assert_eq!(frame(&u, 5).4, &[1, 2, 3, 255].repeat(4)[..]);
    assert_eq!(
        frame(&u, 6).4,
        &[
            255, 255, 255, 255, 0, 0, 0, 255, 255, 255, 255, 255, 0, 0, 0, 255
        ][..]
    );
    c.session.ack();
    let u = wait_for(&r.updates, 1);
    assert!(u.contains(&Update::Resize { w: 100, h: 50 }), "{u:?}");
    c.session.ack();
}

#[test]
fn zrle_palettes_and_runs_and_tight_gradient() {
    let r = run(Some("secret"), "", |mut s| async move {
        assert!(login(&mut s, "secret").await);
        let mut m = header(2);
        // ZRLE 4×1: a packed palette of 2 (1 bit), pixels 0110.
        let z1 = zlib(&[2, 1, 1, 1, 2, 2, 2, 0b0110_0000]);
        m.extend(rect(0, 0, 4, 1, decode::ZRLE));
        m.extend((z1.len() as u32).to_be_bytes());
        m.extend(z1);
        // Tight gradient 2×1 with explicit filter, data under 12 bytes: first pixel 10,20,30 then +1.
        m.extend(rect(0, 5, 2, 1, decode::TIGHT));
        m.extend([0x40, 2, 10, 20, 30, 1, 1, 1]);
        s.write_all(&m).await.unwrap();
        let mut req = [0u8; 10];
        s.read_exact(&mut req).await.unwrap();
    });
    let c = r.connected.unwrap();
    let u = wait_for(&r.updates, 1);
    assert_eq!(
        frame(&u, 0).4,
        &[
            [1, 1, 1, 255],
            [2, 2, 2, 255],
            [2, 2, 2, 255],
            [1, 1, 1, 255]
        ]
        .concat()[..]
    );
    // Gradient: x=1 predicted from left (10,20,30): 11,21,31.
    assert_eq!(frame(&u, 1).4, &[10, 20, 30, 255, 11, 21, 31, 255][..]);
    c.session.ack();
}

#[test]
fn zrle_palette_rle_runs() {
    let r = run(Some("secret"), "", |mut s| async move {
        assert!(login(&mut s, "secret").await);
        let mut m = header(1);
        // Palette RLE, 2 colours: colour 0 for a run of 3, then colour 1 once.
        let z = zlib(&[130, 5, 5, 5, 6, 6, 6, 0x80, 2, 1]);
        m.extend(rect(0, 0, 4, 1, decode::ZRLE));
        m.extend((z.len() as u32).to_be_bytes());
        m.extend(z);
        s.write_all(&m).await.unwrap();
        let mut req = [0u8; 10];
        s.read_exact(&mut req).await.unwrap();
    });
    let c = r.connected.unwrap();
    let u = wait_for(&r.updates, 1);
    assert_eq!(
        frame(&u, 0).4,
        &[
            [5, 5, 5, 255],
            [5, 5, 5, 255],
            [5, 5, 5, 255],
            [6, 6, 6, 255]
        ]
        .concat()[..]
    );
    c.session.ack();
}

#[test]
fn a_wrong_saved_password_asks_and_a_wrong_typed_one_fails_as_authentication() {
    let r = run_n(Some("old"), "nope", 3, |mut s| async move {
        assert!(!login(&mut s, "secret").await);
    });
    match r.connected {
        Err(Failure::AuthFailed { detail }) => {
            assert!(detail.contains("Wrong password"), "{detail}")
        }
        other => panic!("expected an authentication failure, got {:?}", other.err()),
    }
    assert_eq!(
        r.prompts.load(Ordering::SeqCst),
        2,
        "asked after the saved one was refused, then again"
    );
}

#[test]
fn a_typed_password_is_offered_for_saving() {
    let r = run(None, "secret", |mut s| async move {
        assert!(login(&mut s, "secret").await);
        let mut req = [0u8; 1];
        let _ = s.read(&mut req).await;
    });
    let c = r.connected.unwrap();
    assert_eq!(c.save.as_deref().map(String::as_str), Some("secret"));
}

fn ends_with_error<F, Fut>(server: F) -> String
where
    F: FnOnce(TcpStream) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()> + Send,
{
    let r = run(Some("secret"), "", server);
    let _c = r.connected.unwrap();
    match wait_for(&r.updates, 1).pop() {
        Some(Update::End(Some(e))) => e,
        other => panic!("expected an error end, got {other:?}"),
    }
}

#[test]
fn what_the_server_sends_is_checked_before_use() {
    let e = ends_with_error(|mut s| async move {
        login(&mut s, "secret").await;
        let mut m = header(1);
        m.extend(rect(60, 0, 10, 1, decode::RAW));
        s.write_all(&m).await.unwrap();
    });
    assert!(e.contains("outside the desktop"), "{e}");
    let e = ends_with_error(|mut s| async move {
        login(&mut s, "secret").await;
        let mut m = header(1);
        m.extend(rect(0, 0, 20000, 20000, decode::DESKTOP_SIZE));
        s.write_all(&m).await.unwrap();
    });
    assert!(e.contains("larger than"), "{e}");
    let e = ends_with_error(|mut s| async move {
        login(&mut s, "secret").await;
        let mut m = header(1);
        // Plain RLE: one pixel with a run of 255+255+... longer than the 4-pixel tile.
        let z = zlib(&[128, 1, 2, 3, 255, 255, 3]);
        m.extend(rect(0, 0, 4, 1, decode::ZRLE));
        m.extend((z.len() as u32).to_be_bytes());
        m.extend(z);
        s.write_all(&m).await.unwrap();
    });
    assert!(e.contains("run longer"), "{e}");
    let e = ends_with_error(|mut s| async move {
        login(&mut s, "secret").await;
        let mut m = header(1);
        m.extend(rect(0, 0, 4, 4, decode::RRE));
        m.extend(u32::MAX.to_be_bytes());
        s.write_all(&m).await.unwrap();
    });
    assert!(e.contains("more subrectangles"), "{e}");
    let e = ends_with_error(|mut s| async move {
        login(&mut s, "secret").await;
        let mut m = header(1);
        m.extend(rect(0, 0, 4, 4, decode::ZRLE));
        m.extend(u32::MAX.to_be_bytes());
        s.write_all(&m).await.unwrap();
    });
    assert!(e.contains("too large"), "{e}");
}

#[test]
fn keys_pointer_and_clipboard_reach_the_server() {
    let got = Arc::new(Mutex::new(Vec::new()));
    let g = got.clone();
    let r = run(Some("secret"), "", move |mut s| async move {
        login(&mut s, "secret").await;
        // Clipboard from the server.
        let mut m = vec![3, 0, 0, 0];
        m.extend(3u32.to_be_bytes());
        m.extend(b"h\xe9y");
        s.write_all(&m).await.unwrap();
        let mut b = vec![0u8; 8 + 6 + 10];
        s.read_exact(&mut b).await.unwrap();
        *g.lock().unwrap() = b;
    });
    let c = r.connected.unwrap();
    c.session.key(0xff0d, true);
    c.session.pointer(3, 4, 1);
    c.session.clipboard("hé");
    for _ in 0..200 {
        if !got.lock().unwrap().is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let b = got.lock().unwrap().clone();
    assert_eq!(&b[..8], &[4, 1, 0, 0, 0, 0, 0xff, 0x0d]);
    assert_eq!(&b[8..14], &[5, 1, 0, 3, 0, 4]);
    assert_eq!(&b[14..], &[6, 0, 0, 0, 0, 0, 0, 2, b'h', 0xe9]);
    let want = Update::Clipboard("héy".into());
    for _ in 0..200 {
        if r.updates.lock().unwrap().contains(&want) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let u = r.updates.lock().unwrap();
    assert!(u.contains(&want), "{u:?}");
}

#[test]
fn empty_rectangles_draw_nothing() {
    // Found by the fuzz target: an empty CopyRect panicked on chunks of 0.
    let r = run(Some("secret"), "", |mut s| async move {
        login(&mut s, "secret").await;
        let mut m = header(2);
        m.extend(rect(5, 5, 0, 3, decode::COPY_RECT));
        m.extend([0, 0, 0, 0]);
        m.extend(rect(5, 5, 3, 0, decode::TIGHT));
        m.extend([0x00]);
        s.write_all(&m).await.unwrap();
        let mut req = [0u8; 10];
        s.read_exact(&mut req).await.unwrap();
    });
    let c = r.connected.unwrap();
    let u = wait_for(&r.updates, 1);
    assert!(
        u.contains(&Update::Done)
            && !u
                .iter()
                .any(|x| matches!(x, Update::Frame { .. } | Update::End(_))),
        "{u:?}"
    );
    c.session.ack();
}

#[test]
fn rre_overlap_is_capped() {
    let e = ends_with_error(|mut s| async move {
        login(&mut s, "secret").await;
        let mut m = header(1);
        // 17 subrectangles each covering the whole 8×8 rectangle: 17× its area, past the 16× cap.
        m.extend(rect(0, 0, 8, 8, decode::RRE));
        m.extend(17u32.to_be_bytes());
        m.extend([0, 0, 0, 0]);
        for _ in 0..17 {
            m.extend([1, 1, 1, 0, 0, 0, 0, 0, 0, 8, 0, 8]);
        }
        s.write_all(&m).await.unwrap();
    });
    assert!(e.contains("overlap"), "{e}");
}

#[test]
fn an_update_never_sends_more_than_four_desktops_of_pixels() {
    let r = run(Some("secret"), "", |mut s| async move {
        login(&mut s, "secret").await;
        let mut m = header(6);
        for i in 0..6u8 {
            m.extend(rect(0, 0, W, H, decode::RAW));
            m.extend(std::iter::repeat_n(i, usize::from(W) * usize::from(H) * 4));
        }
        s.write_all(&m).await.unwrap();
        let mut req = [0u8; 10];
        s.read_exact(&mut req).await.unwrap();
    });
    let c = r.connected.unwrap();
    let u = wait_for(&r.updates, 1);
    let frames: Vec<_> = u
        .iter()
        .filter(|x| matches!(x, Update::Frame { .. }))
        .collect();
    assert_eq!(frames.len(), 5, "four rectangles, then one full frame");
    assert_eq!(frame(&u, 4).4[..4], [5, 5, 5, 255], "the last state");
    c.session.ack();
}

#[test]
fn keysyms_follow_x11() {
    assert_eq!(keysym("KeyA", "a"), Some(0x61));
    assert_eq!(keysym("KeyA", "A"), Some(0x41));
    assert_eq!(
        keysym("Digit2", "é"),
        Some(0xE9),
        "Latin-1 is its own keysym"
    );
    assert_eq!(keysym("KeyQ", "€"), Some(0x0100_20AC));
    assert_eq!(keysym("Enter", "Enter"), Some(0xFF0D));
    assert_eq!(
        keysym("ShiftRight", "Shift"),
        Some(0xFFE2),
        "the side is kept"
    );
    assert_eq!(keysym("AltRight", "AltGraph"), Some(0xFE03));
    assert_eq!(keysym("KeyE", "Dead"), None);
}

#[test]
fn pane_input_becomes_rfb_events_and_blur_lets_go() {
    use crate::desktop::Input;
    let got = Arc::new(Mutex::new(Vec::new()));
    let g = got.clone();
    let r = run(Some("secret"), "", move |mut s| async move {
        login(&mut s, "secret").await;
        let mut b = vec![0u8; 58];
        s.read_exact(&mut b).await.unwrap();
        *g.lock().unwrap() = b;
    });
    let c = r.connected.unwrap();
    let key = |down| Input::Key {
        code: "KeyA".into(),
        key: "a".into(),
        down,
    };
    c.session.send(key(true));
    c.session.send(Input::Move { x: 3, y: 4 });
    c.session.send(Input::Button {
        button: 2,
        down: true,
    });
    c.session.send(Input::Wheel {
        vertical: true,
        units: 240,
    });
    c.session.send(Input::ReleaseAll);
    for _ in 0..200 {
        if !got.lock().unwrap().is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let b = got.lock().unwrap().clone();
    let ptr = |m: u8| vec![5, m, 0, 3, 0, 4];
    let mut want = vec![4, 1, 0, 0, 0, 0, 0, 0x61];
    want.extend(ptr(0));
    want.extend(ptr(4));
    for _ in 0..2 {
        want.extend(ptr(4 | 8));
        want.extend(ptr(4));
    }
    want.extend([4, 0, 0, 0, 0, 0, 0, 0x61]);
    want.extend(ptr(0));
    assert_eq!(b, want);
}
