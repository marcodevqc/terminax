//! VNC (M7-06): an in-house RFB client (RFC 6143), 3.3 to 3.8, with None and VNC
//! authentication. The desktop is decoded here (see `decode`) and handed to the UI as dirty
//! rectangles; the next update is asked for only once the UI has drawn the last one, so a slow
//! UI slows the server instead of queueing frames. Keys (X keysyms), pointer and clipboard text
//! go back. RFB is not encrypted and VNC authentication is weak: the UI warns as for Telnet.

pub mod decode;
#[cfg(test)]
mod tests;

use std::sync::Arc;
use std::time::Duration;

use des::Des;
use des::cipher::{BlockCipherEncrypt, KeyInit};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::sync::{Semaphore, mpsc};
use zeroize::Zeroizing;

use crate::net::{self, Via};
use crate::ssh::{Answer, Field, Prompt, Prompter};
use crate::ssh::{Failure, runtime};
use decode::{Change, Decoder, bad};

/// Clipboard text from the server beyond this is dropped.
pub const MAX_CLIPBOARD: usize = 1 << 20;
const HANDSHAKE: Duration = Duration::from_secs(20);

/// What the desktop did, for the UI.
#[derive(Debug, PartialEq)]
pub enum Update {
    /// New pixels for a region, RGBA row by row.
    Frame {
        x: u16,
        y: u16,
        w: u16,
        h: u16,
        rgba: Vec<u8>,
    },
    /// The desktop changed size; a full frame follows.
    Resize {
        w: u16,
        h: u16,
    },
    /// One FramebufferUpdate is complete: the UI acks it once drawn ([`VncSession::ack`]).
    Done,
    Bell,
    Clipboard(String),
    /// The connection ended, with the reason when it was not asked for.
    End(Option<String>),
}

pub struct Options {
    pub via: Via,
    pub host: String,
    pub port: u16,
    /// A password saved in the Vault, tried before asking.
    pub password: Option<Zeroizing<String>>,
    pub prompter: Prompter,
    /// Offer "Save in the Vault" when asking (never for a Burner Session).
    pub offer_save: bool,
    pub view_only: bool,
    pub clipboard: bool,
}

pub struct Connected {
    pub session: VncSession,
    pub name: String,
    pub width: u16,
    pub height: u16,
    /// A password the user typed and asked to save.
    pub save: Option<Zeroizing<String>>,
}

enum Msg {
    Bytes(Vec<u8>),
    Close,
}

pub struct VncSession {
    tx: mpsc::UnboundedSender<Msg>,
    acks: Arc<Semaphore>,
    /// The reader: aborted on close, so nothing the server sends afterwards is decoded.
    reader: tokio::task::AbortHandle,
    view_only: bool,
    clipboard: bool,
    held: std::sync::Mutex<Held>,
}

/// RFB sends the whole pointer state each time, and keys must be let go of on blur.
#[derive(Default)]
struct Held {
    x: u16,
    y: u16,
    buttons: u8,
    keys: std::collections::BTreeSet<u32>,
}

/// The X keysym for a DOM key: by its `code` for keys whose side matters, else by `key`.
pub fn keysym(code: &str, key: &str) -> Option<u32> {
    let by_code = match code {
        "ShiftLeft" => Some(0xFFE1),
        "ShiftRight" => Some(0xFFE2),
        "ControlLeft" => Some(0xFFE3),
        "ControlRight" => Some(0xFFE4),
        "AltLeft" => Some(0xFFE9),
        "AltRight" if key != "AltGraph" => Some(0xFFEA),
        "MetaLeft" => Some(0xFFEB),
        "MetaRight" => Some(0xFFEC),
        "NumpadEnter" => Some(0xFF8D),
        _ => None,
    };
    if by_code.is_some() {
        return by_code;
    }
    let named = match key {
        "Backspace" => 0xFF08,
        "Tab" => 0xFF09,
        "Enter" => 0xFF0D,
        "Pause" => 0xFF13,
        "ScrollLock" => 0xFF14,
        "Escape" => 0xFF1B,
        "Home" => 0xFF50,
        "ArrowLeft" => 0xFF51,
        "ArrowUp" => 0xFF52,
        "ArrowRight" => 0xFF53,
        "ArrowDown" => 0xFF54,
        "PageUp" => 0xFF55,
        "PageDown" => 0xFF56,
        "End" => 0xFF57,
        "PrintScreen" => 0xFF61,
        "Insert" => 0xFF63,
        "ContextMenu" => 0xFF67,
        "NumLock" => 0xFF7F,
        "CapsLock" => 0xFFE5,
        "AltGraph" => 0xFE03,
        "Delete" => 0xFFFF,
        "F1" => 0xFFBE,
        "F2" => 0xFFBF,
        "F3" => 0xFFC0,
        "F4" => 0xFFC1,
        "F5" => 0xFFC2,
        "F6" => 0xFFC3,
        "F7" => 0xFFC4,
        "F8" => 0xFFC5,
        "F9" => 0xFFC6,
        "F10" => 0xFFC7,
        "F11" => 0xFFC8,
        "F12" => 0xFFC9,
        _ => {
            let mut chars = key.chars();
            return match (chars.next(), chars.next()) {
                (Some(c), None) => Some(char_keysym(c)),
                _ => None,
            };
        }
    };
    Some(named)
}

/// Latin-1 characters are their own keysym; the rest of Unicode is 0x01000000 + its code point.
fn char_keysym(c: char) -> u32 {
    match u32::from(c) {
        n @ 0x20..=0x7E | n @ 0xA0..=0xFF => n,
        n => 0x0100_0000 | n,
    }
}

impl VncSession {
    /// A key, as an X keysym (RFC 6143 7.5.4).
    pub fn key(&self, keysym: u32, down: bool) {
        if self.view_only {
            return;
        }
        let mut m = vec![4, u8::from(down), 0, 0];
        m.extend_from_slice(&keysym.to_be_bytes());
        let _ = self.tx.send(Msg::Bytes(m));
    }

    /// Pointer position and the buttons held (bit 0 left, 1 middle, 2 right, 3/4 wheel).
    pub fn pointer(&self, x: u16, y: u16, buttons: u8) {
        if self.view_only {
            return;
        }
        let mut m = vec![5, buttons];
        m.extend_from_slice(&x.to_be_bytes());
        m.extend_from_slice(&y.to_be_bytes());
        let _ = self.tx.send(Msg::Bytes(m));
    }

    /// Clipboard text to the server, as Latin-1 (RFB's only text form); others become `?`.
    pub fn clipboard(&self, text: &str) {
        if !self.clipboard || self.view_only {
            return;
        }
        let latin: Vec<u8> = text
            .chars()
            .take(MAX_CLIPBOARD)
            .map(|c| u8::try_from(u32::from(c)).unwrap_or(b'?'))
            .collect();
        let mut m = vec![6, 0, 0, 0];
        m.extend_from_slice(&(latin.len() as u32).to_be_bytes());
        m.extend_from_slice(&latin);
        let _ = self.tx.send(Msg::Bytes(m));
    }

    /// An event from the Pane.
    pub fn send(&self, i: crate::desktop::Input) {
        use crate::desktop::Input;
        let mut h = self.held.lock().unwrap();
        match i {
            Input::Key { code, key, down } => {
                if let Some(k) = keysym(&code, &key) {
                    if down {
                        h.keys.insert(k);
                    } else {
                        h.keys.remove(&k);
                    }
                    self.key(k, down);
                }
            }
            Input::Text { text } => {
                for c in text.chars().take(256) {
                    self.key(char_keysym(c), true);
                    self.key(char_keysym(c), false);
                }
            }
            Input::Move { x, y } => {
                (h.x, h.y) = (x, y);
                self.pointer(x, y, h.buttons);
            }
            Input::Button { button, down } => {
                // The DOM's middle is 1 and right 2; RFB's are bits 1 and 2 the same way.
                let Some(bit) = [1u8, 2, 4].get(usize::from(button)) else {
                    return;
                };
                if down {
                    h.buttons |= bit;
                } else {
                    h.buttons &= !bit;
                }
                self.pointer(h.x, h.y, h.buttons);
            }
            Input::Wheel { vertical, units } => {
                // Buttons 4 and 5 scroll up and down, 6 and 7 left and right: one click a notch.
                let bit = match (vertical, units > 0) {
                    (true, true) => 8,
                    (true, false) => 16,
                    (false, false) => 32,
                    (false, true) => 64,
                };
                let notches = (units.unsigned_abs() / 120).clamp(1, 10);
                for _ in 0..notches {
                    self.pointer(h.x, h.y, h.buttons | bit);
                    self.pointer(h.x, h.y, h.buttons);
                }
            }
            Input::Clipboard { text } => self.clipboard(&text),
            Input::CtrlAltDel => {
                let keys = [0xFFE3, 0xFFE9, 0xFFFF];
                for k in keys {
                    self.key(k, true);
                }
                for k in keys.into_iter().rev() {
                    self.key(k, false);
                }
            }
            Input::ReleaseAll => {
                for k in std::mem::take(&mut h.keys) {
                    self.key(k, false);
                }
                if h.buttons != 0 {
                    h.buttons = 0;
                    self.pointer(h.x, h.y, 0);
                }
            }
            // shortcut: the desktop keeps its size and the Pane scales; send SetDesktopSize when servers that honour it matter.
            Input::Resize { .. } => {}
        }
    }

    /// The UI drew the last update: the next one may be asked for.
    pub fn ack(&self) {
        if self.acks.available_permits() == 0 {
            self.acks.add_permits(1);
        }
    }

    pub fn close(&self) {
        self.reader.abort();
        self.acks.close();
        let _ = self.tx.send(Msg::Close);
    }
}

impl Drop for VncSession {
    fn drop(&mut self) {
        self.close();
    }
}

/// VNC authentication's response: the challenge encrypted with DES, keyed by the password's
/// first 8 bytes with each byte's bits reversed (a quirk of the original implementation).
pub fn vnc_response(challenge: &[u8; 16], password: &str) -> [u8; 16] {
    let mut key = [0u8; 8];
    for (k, b) in key.iter_mut().zip(password.bytes()) {
        *k = b.reverse_bits();
    }
    let des = Des::new_from_slice(&key).expect("an 8-byte key");
    let mut out = *challenge;
    for block in out.as_chunks_mut::<8>().0 {
        des.encrypt_block(block.into());
    }
    key.fill(0);
    out
}

fn proto(e: std::io::Error) -> Failure {
    Failure::Other {
        reason: format!("the VNC server sent something unexpected: {e}"),
    }
}

async fn reason<R: AsyncRead + Unpin>(r: &mut R) -> String {
    let Ok(n) = r.read_u32().await else {
        return "no reason given".into();
    };
    let mut v = vec![0; (n as usize).min(4096)];
    if r.read_exact(&mut v).await.is_err() {
        return "no reason given".into();
    }
    String::from_utf8_lossy(&v).trim().to_owned()
}

/// Connects, asking for the password when there is none or the saved one is refused.
/// Boxed as Send here, where rustc can prove it; callers spawn it.
pub fn connect(
    opts: Options,
    on_update: impl Fn(Update) + Send + Sync + 'static,
) -> net::BoxFuture<Result<Connected, Failure>> {
    Box::pin(connect_inner(opts, on_update))
}

async fn connect_inner(
    opts: Options,
    on_update: impl Fn(Update) + Send + Sync + 'static,
) -> Result<Connected, Failure> {
    let mut password = opts.password.clone();
    let mut error = None;
    let mut asked = false;
    for _ in 0..3 {
        let stream = net::dial(&opts.via, &opts.host, opts.port).await?;
        let r = tokio::time::timeout(
            HANDSHAKE,
            handshake(stream, &opts, &mut password, &mut asked, error.take()),
        )
        .await
        .map_err(|_| Failure::Unreachable {
            reason: "the VNC server stopped answering during login".into(),
        })?;
        match r {
            Ok((stream, dec, name)) => {
                let save = if asked && opts.offer_save {
                    password
                } else {
                    None
                };
                return Ok(start(stream, dec, name, &opts, save, on_update));
            }
            Err(Failure::AuthFailed { detail }) => error = Some(detail),
            Err(f) => return Err(f),
        }
    }
    Err(Failure::AuthFailed {
        detail: error.unwrap_or_else(|| "the password was not accepted".into()),
    })
}

type Ready = (net::Stream, Decoder, String);

async fn handshake(
    mut s: net::Stream,
    opts: &Options,
    password: &mut Option<Zeroizing<String>>,
    asked: &mut bool,
    error: Option<String>,
) -> Result<Ready, Failure> {
    let mut v = [0u8; 12];
    s.read_exact(&mut v).await.map_err(proto)?;
    let minor = match &v {
        [
            b'R',
            b'F',
            b'B',
            b' ',
            b'0',
            b'0',
            b'3',
            b'.',
            a,
            b,
            c,
            b'\n',
        ] if [a, b, c].iter().all(|d| d.is_ascii_digit()) => {
            let m = u32::from(a - b'0') * 100 + u32::from(b - b'0') * 10 + u32::from(c - b'0');
            match m {
                // Apple's 3.889 is 3.8 with extras.
                8.. => 8,
                7 => 7,
                _ => 3,
            }
        }
        _ => return Err(proto(bad("not an RFB 3.x server"))),
    };
    s.write_all(format!("RFB 003.00{minor}\n").as_bytes())
        .await
        .map_err(proto)?;

    let kind = if minor == 3 {
        match s.read_u32().await.map_err(proto)? {
            0 => {
                return Err(Failure::Other {
                    reason: format!("the VNC server refused: {}", reason(&mut s).await),
                });
            }
            k => k as u8,
        }
    } else {
        let n = s.read_u8().await.map_err(proto)?;
        if n == 0 {
            return Err(Failure::Other {
                reason: format!("the VNC server refused: {}", reason(&mut s).await),
            });
        }
        let mut types = vec![0; usize::from(n)];
        s.read_exact(&mut types).await.map_err(proto)?;
        let k = if types.contains(&1) {
            1
        } else if types.contains(&2) {
            2
        } else {
            return Err(Failure::Other {
                reason: format!(
                    "the VNC server asks for a login Terminax does not offer (types {types:?}); VNC password or none are supported"
                ),
            });
        };
        s.write_u8(k).await.map_err(proto)?;
        k
    };
    match kind {
        1 => {}
        2 => {
            let mut challenge = [0u8; 16];
            s.read_exact(&mut challenge).await.map_err(proto)?;
            if password.is_none() || error.is_some() {
                let p = (opts.prompter)(Prompt {
                    hop: format!("{}:{}", opts.host, opts.port),
                    title: "VNC password".into(),
                    instructions: "VNC uses at most 8 characters of the password.".into(),
                    fields: vec![Field {
                        label: "Password".into(),
                        echo: false,
                    }],
                    offer_save: opts.offer_save,
                    error,
                })
                .await;
                let Some(Answer { mut values, save }) = p else {
                    return Err(Failure::Cancelled);
                };
                *password = Some(values.pop().ok_or(Failure::Cancelled)?);
                // Saved only when the user ticked "Save in the Vault".
                *asked = save;
            }
            let pw = password.as_deref().map(String::as_str).unwrap_or("");
            s.write_all(&vnc_response(&challenge, pw))
                .await
                .map_err(proto)?;
        }
        k => return Err(proto(bad(format!("security type {k}")))),
    }
    // 3.3 and 3.7 send no result for None.
    if (kind == 2 || minor == 8) && s.read_u32().await.map_err(proto)? != 0 {
        let why = if minor == 8 {
            reason(&mut s).await
        } else {
            String::new()
        };
        return Err(Failure::AuthFailed {
            detail: if why.is_empty() {
                "the password was not accepted".into()
            } else {
                format!("the password was not accepted ({why})")
            },
        });
    }
    // Shared: other viewers stay connected.
    s.write_u8(1).await.map_err(proto)?;
    let w = s.read_u16().await.map_err(proto)?;
    let h = s.read_u16().await.map_err(proto)?;
    let mut pf = [0u8; 16];
    s.read_exact(&mut pf).await.map_err(proto)?;
    let n = s.read_u32().await.map_err(proto)? as usize;
    if n > 4096 {
        return Err(proto(bad("desktop name too long")));
    }
    let mut name = vec![0; n];
    s.read_exact(&mut name).await.map_err(proto)?;
    let dec = Decoder::new(w, h).map_err(proto)?;

    // 32 bpp, depth 24, little-endian true colour, red at bit 0: bytes arrive as R G B X.
    let mut m = vec![
        0, 0, 0, 0, 32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 0, 8, 16, 0, 0, 0,
    ];
    let enc = [
        decode::COPY_RECT,
        decode::TIGHT,
        decode::ZRLE,
        decode::HEXTILE,
        decode::RRE,
        decode::RAW,
        decode::DESKTOP_SIZE,
    ];
    m.extend_from_slice(&[2, 0]);
    m.extend_from_slice(&(enc.len() as u16).to_be_bytes());
    for e in enc {
        m.extend_from_slice(&e.to_be_bytes());
    }
    m.extend(request(false, w, h));
    s.write_all(&m).await.map_err(proto)?;
    Ok((s, dec, String::from_utf8_lossy(&name).into_owned()))
}

fn request(incremental: bool, w: u16, h: u16) -> [u8; 10] {
    let [w0, w1] = w.to_be_bytes();
    let [h0, h1] = h.to_be_bytes();
    [3, u8::from(incremental), 0, 0, 0, 0, w0, w1, h0, h1]
}

fn start(
    stream: net::Stream,
    mut dec: Decoder,
    name: String,
    opts: &Options,
    save: Option<Zeroizing<String>>,
    on_update: impl Fn(Update) + Send + Sync + 'static,
) -> Connected {
    let (width, height) = (dec.fb.w, dec.fb.h);
    let (mut read, mut write) = tokio::io::split(stream);
    let (tx, mut rx) = mpsc::unbounded_channel::<Msg>();
    let acks = Arc::new(Semaphore::new(0));
    let clipboard = opts.clipboard;
    let on_update = Arc::new(on_update);

    let writer = runtime().spawn(async move {
        while let Some(m) = rx.recv().await {
            match m {
                Msg::Bytes(b) if write.write_all(&b).await.is_ok() => {}
                _ => break,
            }
        }
        let _ = write.shutdown().await;
    });

    // The size first: the reader's first frame must find the canvas already that big.
    on_update(Update::Resize {
        w: width,
        h: height,
    });
    let (tx2, a, up) = (tx.clone(), acks.clone(), on_update.clone());
    let reader = runtime().spawn(async move {
        let r = read_loop(&mut read, &mut dec, &tx2, &a, clipboard, &*up).await;
        writer.abort();
        up(Update::End(r.err().map(|e| e.to_string())));
    });

    Connected {
        session: VncSession {
            tx,
            acks,
            reader: reader.abort_handle(),
            view_only: opts.view_only,
            clipboard,
            held: Default::default(),
        },
        name,
        width,
        height,
        save,
    }
}

/// Runs server messages from `data` through the decoder on a 64×48 desktop, as a connected
/// Session would, for the fuzz target (`fuzz/fuzz_targets/vnc.rs`).
pub fn fuzz_server_messages(data: &[u8]) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("a runtime");
    rt.block_on(async {
        let mut dec = Decoder::new(64, 48).expect("a small desktop");
        let (tx, _rx) = mpsc::unbounded_channel();
        let acks = Semaphore::new(Semaphore::MAX_PERMITS);
        let mut r = data;
        let _ = read_loop(&mut r, &mut dec, &tx, &acks, true, &|_| {}).await;
    });
}

async fn read_loop<R: AsyncRead + Unpin>(
    r: &mut R,
    dec: &mut Decoder,
    tx: &mpsc::UnboundedSender<Msg>,
    acks: &Semaphore,
    clipboard: bool,
    up: &(dyn Fn(Update) + Send + Sync),
) -> std::io::Result<()> {
    loop {
        let kind = match r.read_u8().await {
            Ok(k) => k,
            // The server or the user hung up.
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(e) => return Err(e),
        };
        match kind {
            0 => {
                r.read_u8().await?;
                let n = r.read_u16().await?;
                // Overlapping rectangles could send the desktop many times over: past four
                // desktops' worth, one full frame goes at the end instead.
                let budget = dec.fb.px.len() * 4;
                let mut sent = 0usize;
                for _ in 0..n {
                    let (x, y, w, h) = (
                        r.read_u16().await?,
                        r.read_u16().await?,
                        r.read_u16().await?,
                        r.read_u16().await?,
                    );
                    let enc = r.read_i32().await?;
                    match dec.rect(r, (x, y, w, h), enc).await? {
                        Change::Resized => up(Update::Resize {
                            w: dec.fb.w,
                            h: dec.fb.h,
                        }),
                        Change::Pixels if w > 0 && h > 0 && sent <= budget => {
                            sent += usize::from(w) * usize::from(h) * 4;
                            if sent <= budget {
                                up(Update::Frame {
                                    x,
                                    y,
                                    w,
                                    h,
                                    rgba: dec.fb.region(x, y, w, h),
                                });
                            }
                        }
                        Change::Pixels => {}
                    }
                }
                if sent > budget {
                    let (w, h) = (dec.fb.w, dec.fb.h);
                    up(Update::Frame {
                        x: 0,
                        y: 0,
                        w,
                        h,
                        rgba: dec.fb.px.clone(),
                    });
                }
                up(Update::Done);
                // The next update only once the UI drew this one.
                acks.acquire().await.map_err(|_| bad("closed"))?.forget();
                if tx
                    .send(Msg::Bytes(request(true, dec.fb.w, dec.fb.h).to_vec()))
                    .is_err()
                {
                    return Ok(());
                }
            }
            1 => {
                let mut head = [0u8; 5];
                r.read_exact(&mut head).await?;
                let n = usize::from(u16::from_be_bytes([head[3], head[4]]));
                let mut skip = vec![0; n * 6];
                r.read_exact(&mut skip).await?;
            }
            2 => up(Update::Bell),
            3 => {
                let mut pad = [0u8; 3];
                r.read_exact(&mut pad).await?;
                let n = r.read_u32().await? as usize;
                let keep = n.min(MAX_CLIPBOARD);
                let mut text = vec![0; keep];
                r.read_exact(&mut text).await?;
                // The rest is read and dropped, a chunk at a time.
                let mut left = n - keep;
                let mut sink = [0u8; 8192];
                while left > 0 {
                    let k = left.min(sink.len());
                    r.read_exact(&mut sink[..k]).await?;
                    left -= k;
                }
                if clipboard {
                    up(Update::Clipboard(
                        text.iter().map(|&b| char::from(b)).collect(),
                    ));
                }
            }
            k => return Err(bad(format!("unknown server message {k}"))),
        }
    }
}
