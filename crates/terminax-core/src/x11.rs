//! X11 forwarding (M7-03). The Session asks the server for forwarding with a fake
//! MIT-MAGIC-COOKIE-1; the server listens on its side, and each X11 channel it opens is checked
//! against the fake cookie, which is then replaced by the real one before the bytes reach the
//! local X server. No local port is ever opened. Untrusted (the default) hands the remote
//! clients a cookie `xauth` makes with the X server's SECURITY extension, fresh per channel;
//! trusted hands them the display's own cookie.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub const MIT: &str = "MIT-MAGIC-COOKIE-1";
/// X11 connections one Session may hold open at once; more are closed.
pub const MAX_OPEN: usize = 256;

/// Where the local X server listens.
#[derive(Debug, Clone, PartialEq)]
pub enum Addr {
    Unix(PathBuf),
    Tcp(String, u16),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Display {
    pub addr: Addr,
    pub number: u32,
    pub screen: u32,
    /// As written (`:0`, `localhost:10.0`): what `xauth` is given.
    pub name: String,
}

/// `:0`, `:0.1`, `unix:0`, `localhost:10.0`, `[::1]:0`, or XQuartz's `/path/org.xquartz:0`.
pub fn parse_display(s: &str) -> Option<Display> {
    let s = s.trim();
    let (host, rest) = s.rsplit_once(':')?;
    let (n, screen) = match rest.split_once('.') {
        Some((n, sc)) => (n, sc.parse().ok()?),
        None => (rest, 0),
    };
    let number: u32 = n.parse().ok()?;
    let addr = if host.starts_with('/') {
        Addr::Unix(PathBuf::from(s))
    } else if (host.is_empty() || host == "unix") && cfg!(unix) {
        Addr::Unix(PathBuf::from(format!("/tmp/.X11-unix/X{number}")))
    } else {
        let h = host.trim_start_matches('[').trim_end_matches(']');
        let h = if h.is_empty() || h == "unix" {
            "localhost"
        } else {
            h
        };
        Addr::Tcp(h.to_owned(), u16::try_from(6000 + number).ok()?)
    };
    Some(Display {
        addr,
        number,
        screen,
        name: s.to_owned(),
    })
}

const LOCAL: u16 = 256;
const WILD: u16 = 65535;
const INTERNET: u16 = 0;

struct Entry<'a> {
    family: u16,
    address: &'a [u8],
    number: &'a [u8],
    name: &'a [u8],
    data: &'a [u8],
}

/// The entries of an Xauthority file; a truncated tail is ignored.
fn entries(mut b: &[u8]) -> Vec<Entry<'_>> {
    fn field<'a>(b: &mut &'a [u8]) -> Option<&'a [u8]> {
        let n = usize::from(u16::from_be_bytes([*b.first()?, *b.get(1)?]));
        let v = b.get(2..2 + n)?;
        *b = &b[2 + n..];
        Some(v)
    }
    let mut out = Vec::new();
    while b.len() >= 2 {
        let family = u16::from_be_bytes([b[0], b[1]]);
        b = &b[2..];
        let (Some(address), Some(number), Some(name), Some(data)) =
            (field(&mut b), field(&mut b), field(&mut b), field(&mut b))
        else {
            break;
        };
        out.push(Entry {
            family,
            address,
            number,
            name,
            data,
        });
    }
    out
}

/// The display's MIT-MAGIC-COOKIE-1 in an Xauthority file, as Xlib picks it.
pub fn cookie(xauth: &[u8], d: &Display, hostname: &str) -> Option<Vec<u8>> {
    let number = d.number.to_string();
    let loopback = |h: &str| matches!(h, "localhost" | "127.0.0.1" | "::1");
    entries(xauth)
        .into_iter()
        .filter(|e| e.number == number.as_bytes() && e.name == MIT.as_bytes())
        .find(|e| match (&d.addr, e.family) {
            (_, WILD) => true,
            (Addr::Unix(_), LOCAL) => e.address == hostname.as_bytes(),
            (Addr::Tcp(h, _), LOCAL) => loopback(h) && e.address == hostname.as_bytes(),
            (Addr::Tcp(h, _), INTERNET) => h
                .parse::<std::net::Ipv4Addr>()
                .or_else(|e| {
                    if loopback(h) {
                        Ok("127.0.0.1".parse().unwrap())
                    } else {
                        Err(e)
                    }
                })
                .is_ok_and(|ip| e.address == ip.octets()),
            _ => false,
        })
        .map(|e| e.data.to_vec())
}

/// What a channel's first bytes (the X11 connection setup) come to.
#[derive(Debug, PartialEq)]
pub enum Setup {
    /// Not all of it yet.
    More,
    /// Not the fake cookie, or not X11: the channel is closed.
    Refuse,
    /// The setup to send instead, and how many bytes of the input it replaces.
    Pass { head: Vec<u8>, used: usize },
}

const fn pad4(n: usize) -> usize {
    (n + 3) & !3
}

/// Checks the setup's cookie against `fake` and puts `real` (or no authorization) in its place.
pub fn rewrite(buf: &[u8], fake: &[u8], real: Option<&[u8]>) -> Setup {
    if buf.len() < 12 {
        return Setup::More;
    }
    let big = match buf[0] {
        b'B' => true,
        b'l' => false,
        _ => return Setup::Refuse,
    };
    let u16_at = |i: usize| {
        let b = [buf[i], buf[i + 1]];
        usize::from(if big {
            u16::from_be_bytes(b)
        } else {
            u16::from_le_bytes(b)
        })
    };
    let (n, d) = (u16_at(6), u16_at(8));
    if n != MIT.len() || d != fake.len() {
        return Setup::Refuse;
    }
    let used = 12 + pad4(n) + pad4(d);
    if buf.len() < used {
        return Setup::More;
    }
    let name = &buf[12..12 + n];
    let data = &buf[12 + pad4(n)..12 + pad4(n) + d];
    // Constant time over the cookie, as sshd compares it.
    let same =
        data.len() == fake.len() && data.iter().zip(fake).fold(0u8, |a, (x, y)| a | (x ^ y)) == 0;
    if name != MIT.as_bytes() || !same {
        return Setup::Refuse;
    }
    let (rn, rd): (&[u8], &[u8]) = match real {
        Some(c) => (MIT.as_bytes(), c),
        None => (b"", b""),
    };
    let put = |v: usize| {
        let v = v as u16;
        if big {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        }
    };
    let mut head = Vec::with_capacity(12 + pad4(rn.len()) + pad4(rd.len()));
    head.extend_from_slice(&buf[..6]);
    head.extend_from_slice(&put(rn.len()));
    head.extend_from_slice(&put(rd.len()));
    head.extend_from_slice(&buf[10..12]);
    for part in [rn, rd] {
        head.extend_from_slice(part);
        head.resize(pad4(head.len()), 0);
    }
    Setup::Pass { head, used }
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn hostname() -> String {
    #[cfg(unix)]
    {
        let mut b = [0u8; 256];
        // SAFETY: the buffer is valid for its length; gethostname NUL-terminates within it or truncates.
        if unsafe { libc::gethostname(b.as_mut_ptr().cast(), b.len()) } == 0 {
            let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
            return String::from_utf8_lossy(&b[..end]).into_owned();
        }
    }
    std::env::var("COMPUTERNAME").unwrap_or_default()
}

fn xauthority() -> Option<PathBuf> {
    std::env::var_os("XAUTHORITY")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".Xauthority")))
}

/// An untrusted cookie made by the X server (SECURITY extension) through `xauth generate`.
fn untrusted(d: &Display, cookies: Option<&Path>) -> Result<Vec<u8>, String> {
    // xauth only writes to a file: the per-user runtime folder (memory, on Linux) when there is
    // one, so a Burner Session's cookie never touches the disk; removed straight after.
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|d| d.is_dir())
        .unwrap_or_else(std::env::temp_dir);
    let dir = base.join(format!(
        "terminax-x11-{}-{}",
        std::process::id(),
        hex(&random::<8>())
    ));
    std::fs::create_dir(&dir).map_err(|e| e.to_string())?;
    let file = dir.join("auth");
    // The authorization lives while a client uses it; one is made per channel, so 60 s is plenty.
    let mut xauth = std::process::Command::new("xauth");
    if let Some(c) = cookies {
        // How xauth itself reaches the display to ask for the cookie.
        xauth.env("XAUTHORITY", c);
    }
    let out = xauth
        .arg("-q")
        .arg("-f")
        .arg(&file)
        .args(["generate", &d.name, ".", "untrusted", "timeout", "60"])
        .stdin(std::process::Stdio::null())
        .output();
    let got = std::fs::read(&file).ok();
    let _ = std::fs::remove_dir_all(&dir);
    let out = out.map_err(|e| format!("xauth could not run ({e})"))?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        return Err(format!("xauth could not make an untrusted cookie: {why}"));
    }
    got.as_deref()
        .and_then(|b| {
            entries(b)
                .into_iter()
                .find(|e| e.name == MIT.as_bytes())
                .map(|e| e.data.to_vec())
        })
        .ok_or_else(|| "xauth made no cookie".into())
}

fn random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).expect("the system's random source");
    b
}

/// One Session's X11 forwarding.
pub struct X11 {
    pub display: Display,
    fake: [u8; 16],
    trusted: bool,
    /// The Xauthority file holding the display's cookie.
    cookies: Option<PathBuf>,
    /// Set once the server agreed; until then, and if it refused, every X11 channel is refused.
    on: AtomicBool,
    open: AtomicUsize,
    on_count: Box<dyn Fn(usize) + Send + Sync>,
}

impl X11 {
    /// `display` from Settings, else `DISPLAY`, else (Windows) `localhost:0`. Untrusted needs
    /// `xauth` and the X server's SECURITY extension: checked here, so the Session can say why.
    pub fn prepare(
        display: Option<&str>,
        trusted: bool,
        cookies: Option<PathBuf>,
        on_count: impl Fn(usize) + Send + Sync + 'static,
    ) -> Result<Arc<X11>, String> {
        let cookies = cookies.or_else(xauthority);
        let name = display
            .filter(|d| !d.trim().is_empty())
            .map(str::to_owned)
            .or_else(|| std::env::var("DISPLAY").ok().filter(|d| !d.is_empty()))
            .or_else(|| cfg!(windows).then(|| "localhost:0".to_owned()))
            .ok_or("no X display: DISPLAY is not set")?;
        let display = parse_display(&name)
            .ok_or_else(|| format!("the X display \u{201c}{name}\u{201d} is not valid"))?;
        if !trusted {
            untrusted(&display, cookies.as_deref()).map_err(|e| format!("{e}. Turn on \u{201c}Trusted\u{201d} in the Profile to use the display's own cookie"))?;
        }
        Ok(Arc::new(X11 {
            display,
            fake: random(),
            trusted,
            cookies,
            on: AtomicBool::new(false),
            open: AtomicUsize::new(0),
            on_count: Box::new(on_count),
        }))
    }

    /// The fake cookie the server hands its clients, in hex as the request carries it.
    pub fn fake_hex(&self) -> String {
        hex(&self.fake)
    }

    /// The server agreed: channels are let through, and the count (0) tells the UI.
    pub fn agreed(&self) {
        self.on.store(true, Ordering::SeqCst);
        (self.on_count)(0);
    }

    pub fn is_on(&self) -> bool {
        self.on.load(Ordering::SeqCst)
    }

    /// The cookie to hand the X server. `Err` closes the channel: untrusted never falls back to
    /// no cookie, which an X server allowing local users (xhost) would treat as trusted.
    fn real(&self) -> Result<Option<Vec<u8>>, ()> {
        if self.trusted {
            let file = self.cookies.as_ref().and_then(|c| std::fs::read(c).ok());
            Ok(file.and_then(|f| cookie(&f, &self.display, &hostname())))
        } else {
            match untrusted(&self.display, self.cookies.as_deref()) {
                Ok(c) if !c.is_empty() => Ok(Some(c)),
                _ => Err(()),
            }
        }
    }

    /// Carries one X11 channel to the local X server, after checking its cookie.
    pub async fn serve<S>(self: Arc<Self>, mut chan: S)
    where
        S: AsyncRead + AsyncWrite + Unpin + Send,
    {
        let mut buf = Vec::with_capacity(64);
        // One deadline for the whole setup: a server dribbling bytes holds nothing for long.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        let (head, used, _slot) = loop {
            let mut b = [0u8; 64];
            let n = match tokio::time::timeout_at(deadline, chan.read(&mut b)).await {
                Ok(Ok(n)) if n > 0 => n,
                _ => return,
            };
            buf.extend_from_slice(&b[..n]);
            // A real cookie is fetched (and an untrusted one made) only once the fake one matched.
            match rewrite(&buf, &self.fake, Some(&[])) {
                Setup::More => continue,
                Setup::Refuse => return,
                Setup::Pass { used, .. } => {
                    // Taken atomically once the cookie matched; released on every way out.
                    let Some(slot) = Slot::take(&self) else {
                        return;
                    };
                    let Ok(real) = tokio::task::block_in_place(|| self.real()) else {
                        return;
                    };
                    match rewrite(&buf, &self.fake, real.as_deref()) {
                        Setup::Pass { head, .. } => break (head, used, slot),
                        _ => return,
                    }
                }
            }
        };
        let _ = match &self.display.addr {
            #[cfg(unix)]
            Addr::Unix(p) => match tokio::net::UnixStream::connect(p).await {
                Ok(mut x) => pipe(&mut chan, &mut x, &head, &buf[used..]).await,
                Err(_) => Ok(()),
            },
            #[cfg(not(unix))]
            Addr::Unix(_) => Ok(()),
            Addr::Tcp(h, p) => match tokio::net::TcpStream::connect((h.as_str(), *p)).await {
                Ok(mut x) => pipe(&mut chan, &mut x, &head, &buf[used..]).await,
                Err(_) => Ok(()),
            },
        };
    }
}

/// One of a Session's [`MAX_OPEN`] X11 connections.
struct Slot<'a>(&'a X11);

impl<'a> Slot<'a> {
    fn take(x: &'a X11) -> Option<Self> {
        let n = x
            .open
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
                (n < MAX_OPEN).then_some(n + 1)
            })
            .ok()?;
        (x.on_count)(n + 1);
        Some(Slot(x))
    }
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        let n = self.0.open.fetch_sub(1, Ordering::SeqCst) - 1;
        (self.0.on_count)(n);
    }
}

async fn pipe<A, B>(a: &mut A, b: &mut B, head: &[u8], rest: &[u8]) -> std::io::Result<()>
where
    A: AsyncRead + AsyncWrite + Unpin,
    B: AsyncRead + AsyncWrite + Unpin,
{
    b.write_all(head).await?;
    b.write_all(rest).await?;
    tokio::io::copy_bidirectional(a, b).await.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup(big: bool, name: &[u8], data: &[u8]) -> Vec<u8> {
        let p = |v: usize| {
            if big {
                (v as u16).to_be_bytes()
            } else {
                (v as u16).to_le_bytes()
            }
        };
        let mut v = vec![if big { b'B' } else { b'l' }, 0];
        v.extend_from_slice(&p(11));
        v.extend_from_slice(&p(0));
        v.extend_from_slice(&p(name.len()));
        v.extend_from_slice(&p(data.len()));
        v.extend_from_slice(&[0, 0]);
        for part in [name, data] {
            v.extend_from_slice(part);
            v.resize(pad4(v.len()), 0);
        }
        v
    }

    #[test]
    fn displays() {
        let d = parse_display(":0").unwrap();
        assert_eq!((d.number, d.screen), (0, 0));
        assert_eq!(
            parse_display("localhost:10.2").unwrap().addr,
            Addr::Tcp("localhost".into(), 6010)
        );
        assert_eq!(
            parse_display("[::1]:1").unwrap().addr,
            Addr::Tcp("::1".into(), 6001)
        );
        #[cfg(unix)]
        {
            assert_eq!(d.addr, Addr::Unix("/tmp/.X11-unix/X0".into()));
            assert_eq!(
                parse_display("unix:3").unwrap().addr,
                Addr::Unix("/tmp/.X11-unix/X3".into())
            );
        }
        let q = "/private/tmp/com.apple.launchd.x/org.xquartz:0";
        assert_eq!(parse_display(q).unwrap().addr, Addr::Unix(q.into()));
        assert!(parse_display("nope").is_none() && parse_display(":x").is_none());
    }

    #[test]
    fn the_fake_cookie_is_swapped_for_the_real_one_in_either_byte_order() {
        let fake = [7u8; 16];
        for big in [true, false] {
            let mut input = setup(big, MIT.as_bytes(), &fake);
            input.extend_from_slice(b"rest");
            assert_eq!(rewrite(&input[..13], &fake, None), Setup::More);
            let Setup::Pass { head, used } = rewrite(&input, &fake, Some(&[9; 16])) else {
                panic!()
            };
            assert_eq!(head, setup(big, MIT.as_bytes(), &[9; 16]));
            assert_eq!(&input[used..], b"rest");
            let Setup::Pass { head, .. } = rewrite(&input, &fake, None) else {
                panic!()
            };
            assert_eq!(
                head,
                setup(big, b"", b""),
                "no local cookie: no authorization"
            );
        }
    }

    #[test]
    fn a_wrong_or_missing_cookie_is_refused() {
        let fake = [7u8; 16];
        assert_eq!(
            rewrite(&setup(true, MIT.as_bytes(), &[8; 16]), &fake, None),
            Setup::Refuse
        );
        assert_eq!(
            rewrite(&setup(true, MIT.as_bytes(), &[7; 15]), &fake, None),
            Setup::Refuse
        );
        assert_eq!(rewrite(&setup(true, b"", b""), &fake, None), Setup::Refuse);
        assert_eq!(
            rewrite(&setup(false, b"XDM-AUTHORIZATION-1", &fake), &fake, None),
            Setup::Refuse
        );
        assert_eq!(rewrite(b"GET / HTTP/1.1\r\n", &fake, None), Setup::Refuse);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn untrusted_never_falls_back_to_no_cookie() {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let x = Arc::new(X11 {
            display: Display {
                addr: Addr::Tcp("127.0.0.1".into(), port),
                number: 0,
                screen: 0,
                name: "127.0.0.1:0".into(),
            },
            fake: [7; 16],
            trusted: false,
            // xauth cannot reach display 0 there: no untrusted cookie can be made.
            cookies: Some("/nonexistent".into()),
            on: AtomicBool::new(true),
            open: AtomicUsize::new(0),
            on_count: Box::new(|_| {}),
        });
        let (mut ours, theirs) = tokio::io::duplex(4096);
        let task = tokio::spawn(x.serve(theirs));
        ours.write_all(&setup(false, MIT.as_bytes(), &[7; 16]))
            .await
            .unwrap();
        task.await.unwrap();
        let mut b = [0u8; 1];
        assert_eq!(ours.read(&mut b).await.unwrap(), 0, "the channel is closed");
        let accepted = tokio::time::timeout(Duration::from_millis(200), l.accept()).await;
        assert!(accepted.is_err(), "nothing reached the X server");
    }

    fn xauth_entry(family: u16, addr: &[u8], number: &str, data: &[u8]) -> Vec<u8> {
        let mut v = family.to_be_bytes().to_vec();
        for f in [addr, number.as_bytes(), MIT.as_bytes(), data] {
            v.extend_from_slice(&(f.len() as u16).to_be_bytes());
            v.extend_from_slice(f);
        }
        v
    }

    #[test]
    fn the_local_cookie_is_found_as_xlib_finds_it() {
        let mut file = xauth_entry(LOCAL, b"other", "0", &[1; 16]);
        file.extend(xauth_entry(LOCAL, b"box", "1", &[2; 16]));
        file.extend(xauth_entry(LOCAL, b"box", "0", &[3; 16]));
        file.extend(xauth_entry(INTERNET, &[127, 0, 0, 1], "99", &[4; 16]));
        file.extend(xauth_entry(WILD, b"", "5", &[5; 16]));
        file.extend_from_slice(&[0, 1, 0]); // a truncated tail
        let c = |s: &str| cookie(&file, &parse_display(s).unwrap(), "box");
        #[cfg(unix)]
        assert_eq!(c(":0"), Some(vec![3; 16]));
        assert_eq!(c("127.0.0.1:99"), Some(vec![4; 16]));
        assert_eq!(c("localhost:99"), Some(vec![4; 16]));
        assert_eq!(c("localhost:1"), Some(vec![2; 16]));
        assert_eq!(c("10.0.0.9:5"), Some(vec![5; 16]));
        assert_eq!(c("10.0.0.9:0"), None);
    }
}
