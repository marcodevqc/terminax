//! Telnet: a terminal Session over plain TCP, with a small option negotiation (ADR 0011).

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch};

use crate::flow::Flow;
use crate::local::MAX_QUEUED_INPUT;
use crate::session::{Event, Size, TerminalSession};
use crate::ssh::{Failure, runtime};
use crate::{Error, Result};

const IAC: u8 = 255;
const DONT: u8 = 254;
const DO: u8 = 253;
const WONT: u8 = 252;
const WILL: u8 = 251;
const SB: u8 = 250;
const SE: u8 = 240;

const BINARY: u8 = 0;
const ECHO: u8 = 1;
const SGA: u8 = 3;
const TTYPE: u8 = 24;
const NAWS: u8 = 31;

/// What we answer `TERMINAL-TYPE SEND` with.
const TERM: &[u8] = b"XTERM-256COLOR";
/// Longest subnegotiation we hold; a server that never ends one is cut off.
const MAX_SB: usize = 1024;
/// Negotiation answers waiting for a server that does not read them; past this it is cut off.
const MAX_REPLY_QUEUED: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum St {
    Data,
    Iac,
    /// After WILL, WONT, DO or DONT: the option byte comes next.
    Opt(u8),
    Sb,
    SbIac,
    /// After a CR from the server: a NUL that follows is padding.
    Cr,
}

/// Telnet's byte stream, both ways. Pure: no I/O, so every rule is a unit test.
pub struct Codec {
    st: St,
    sb: Vec<u8>,
    /// Options we perform, as agreed with the server (indexed by option byte).
    us: [bool; 256],
    /// Options the server performs.
    him: [bool; 256],
    size: Size,
}

/// What a chunk from the server turned into.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Decoded {
    /// For the terminal.
    pub data: Vec<u8>,
    /// Negotiation answers for the server.
    pub reply: Vec<u8>,
    /// The server broke the protocol (an endless subnegotiation): hang up.
    pub broken: bool,
}

impl Codec {
    pub fn new(size: Size) -> Self {
        Self {
            st: St::Data,
            sb: Vec::new(),
            us: [false; 256],
            him: [false; 256],
            size,
        }
    }

    pub fn decode(&mut self, bytes: &[u8]) -> Decoded {
        let mut out = Decoded::default();
        for &b in bytes {
            self.st = match self.st {
                St::Data | St::Cr => {
                    let after_cr = self.st == St::Cr;
                    match b {
                        IAC => St::Iac,
                        0 if after_cr && !self.him[BINARY as usize] => St::Data,
                        b'\r' => {
                            out.data.push(b);
                            St::Cr
                        }
                        _ => {
                            out.data.push(b);
                            St::Data
                        }
                    }
                }
                St::Iac => match b {
                    IAC => {
                        out.data.push(IAC);
                        St::Data
                    }
                    WILL | WONT | DO | DONT => St::Opt(b),
                    SB => {
                        self.sb.clear();
                        St::Sb
                    }
                    // NOP, GA, DM, BRK and the rest carry nothing for us.
                    _ => St::Data,
                },
                St::Opt(verb) => {
                    self.negotiate(verb, b, &mut out.reply);
                    St::Data
                }
                St::Sb => match b {
                    IAC => St::SbIac,
                    _ => self.sb_push(b, &mut out),
                },
                St::SbIac => match b {
                    SE => {
                        self.subnegotiation(&mut out.reply);
                        St::Data
                    }
                    IAC => self.sb_push(IAC, &mut out),
                    // A stray command inside a subnegotiation: drop it, keep reading.
                    _ => St::Sb,
                },
            };
            if out.broken {
                break;
            }
        }
        out
    }

    fn sb_push(&mut self, b: u8, out: &mut Decoded) -> St {
        if self.sb.len() >= MAX_SB {
            out.broken = true;
            return St::Data;
        }
        self.sb.push(b);
        St::Sb
    }

    // RFC 1143 in short: answer only a request that changes the state, so two sides that
    // disagree never bounce the same option back and forth.
    fn negotiate(&mut self, verb: u8, opt: u8, reply: &mut Vec<u8>) {
        let i = opt as usize;
        match verb {
            DO if matches!(opt, BINARY | SGA | TTYPE | NAWS) => {
                if !self.us[i] {
                    self.us[i] = true;
                    reply.extend([IAC, WILL, opt]);
                    if opt == NAWS {
                        reply.extend(self.naws());
                    }
                }
            }
            DO => reply.extend([IAC, WONT, opt]),
            DONT if self.us[i] => {
                self.us[i] = false;
                reply.extend([IAC, WONT, opt]);
            }
            WILL if matches!(opt, BINARY | ECHO | SGA) => {
                if !self.him[i] {
                    self.him[i] = true;
                    reply.extend([IAC, DO, opt]);
                }
            }
            WILL => reply.extend([IAC, DONT, opt]),
            WONT if self.him[i] => {
                self.him[i] = false;
                reply.extend([IAC, DONT, opt]);
            }
            _ => {}
        }
    }

    fn subnegotiation(&mut self, reply: &mut Vec<u8>) {
        // TERMINAL-TYPE SEND
        if self.sb[..] == [TTYPE, 1] && self.us[TTYPE as usize] {
            reply.extend([IAC, SB, TTYPE, 0]);
            reply.extend(TERM);
            reply.extend([IAC, SE]);
        }
    }

    /// The window size, if the server asked for it; sent again on every resize.
    pub fn resize(&mut self, size: Size) -> Vec<u8> {
        self.size = size;
        if self.us[NAWS as usize] {
            self.naws()
        } else {
            Vec::new()
        }
    }

    fn naws(&self) -> Vec<u8> {
        let mut v = vec![IAC, SB, NAWS];
        for n in [self.size.cols.max(1), self.size.rows.max(1)] {
            for b in n.to_be_bytes() {
                v.push(b);
                if b == IAC {
                    v.push(IAC);
                }
            }
        }
        v.extend([IAC, SE]);
        v
    }

    /// Keyboard bytes as Telnet wants them: `0xFF` doubled and, outside binary mode, a CR
    /// that is not followed by LF sent as `CR NUL`.
    pub fn encode(&self, data: &[u8]) -> Vec<u8> {
        let binary = self.us[BINARY as usize];
        let mut v = Vec::with_capacity(data.len() + 8);
        for (i, &b) in data.iter().enumerate() {
            v.push(b);
            if b == IAC {
                v.push(IAC);
            } else if b == b'\r' && !binary && data.get(i + 1) != Some(&b'\n') {
                v.push(0);
            }
        }
        v
    }
}

enum Cmd {
    /// Keyboard bytes, encoded when sent.
    Data(Vec<u8>),
    /// Negotiation answers, already encoded.
    Raw(Vec<u8>),
    Resize(Size),
}

pub struct TelnetSession {
    /// Set on close: ends both the reader and the writer.
    stop: Option<watch::Sender<bool>>,
    tx: Option<mpsc::UnboundedSender<Cmd>>,
    queued: Arc<AtomicUsize>,
    flow: Arc<Flow>,
    closed: bool,
}

fn net(e: impl std::fmt::Display) -> Failure {
    Failure::Unreachable {
        reason: e.to_string(),
    }
}

/// Connect to `host:port` and start reading. Events go to `on_event` from a reader thread, as
/// for SSH. Nothing is sent before the server starts negotiating.
pub async fn connect(
    host: &str,
    port: u16,
    size: Size,
    flow: Arc<Flow>,
    on_event: impl FnMut(Event) + Send + 'static,
) -> std::result::Result<TelnetSession, Failure> {
    // Resolve first, so a name that does not exist gets its own words, not the resolver's.
    let addrs: Vec<_> = tokio::net::lookup_host((host, port))
        .await
        .map_err(|_| net(format!("{host} was not found; check the name")))?
        .collect();
    let stream = tokio::time::timeout(Duration::from_secs(15), TcpStream::connect(&addrs[..]))
        .await
        .map_err(|_| net(format!("{host} did not answer within 15 seconds")))?
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::ConnectionRefused => net(format!("{host} refused the connection")),
            _ => net(e),
        })?;
    let _ = stream.set_nodelay(true);
    let (mut read, mut write) = stream.into_split();

    let codec = Arc::new(std::sync::Mutex::new(Codec::new(size)));
    let (tx, mut rx) = mpsc::unbounded_channel::<Cmd>();
    let queued = Arc::new(AtomicUsize::new(0));
    // Answers queued but not yet written: a server that negotiates without reading is cut off.
    let replies = Arc::new(AtomicUsize::new(0));
    let (stop, stopped) = watch::channel(false);
    let mut writer_stopped = stopped.clone();

    let (c, q, r) = (codec.clone(), queued.clone(), replies.clone());
    runtime().spawn(async move {
        let work = async {
            while let Some(cmd) = rx.recv().await {
                let bytes = match cmd {
                    Cmd::Data(d) => {
                        q.fetch_sub(d.len(), Ordering::SeqCst);
                        c.lock().unwrap().encode(&d)
                    }
                    Cmd::Raw(b) => {
                        r.fetch_sub(b.len(), Ordering::SeqCst);
                        b
                    }
                    Cmd::Resize(s) => c.lock().unwrap().resize(s),
                };
                if !bytes.is_empty() && write.write_all(&bytes).await.is_err() {
                    break;
                }
            }
        };
        tokio::select! {
            _ = work => {}
            _ = writer_stopped.wait_for(|s| *s) => {}
        }
        let _ = write.shutdown().await;
    });

    let (reply, mut on_event) = (tx.clone(), on_event);
    let reader_flow = flow.clone();
    let mut stopped = stopped;
    thread::Builder::new()
        .name("terminax-telnet-read".into())
        .spawn(move || {
            runtime().block_on(async {
                let mut buf = vec![0u8; 64 * 1024];
                loop {
                    // close() ends the read at once, even from a server that sends nothing.
                    let n = tokio::select! {
                        r = read.read(&mut buf) => match r {
                            Ok(0) | Err(_) => break,
                            Ok(n) => n,
                        },
                        _ = stopped.wait_for(|s| *s) => return,
                    };
                    let mut d = codec.lock().unwrap().decode(&buf[..n]);
                    if !d.reply.is_empty() {
                        let n = d.reply.len();
                        if replies.fetch_add(n, Ordering::SeqCst) + n > MAX_REPLY_QUEUED {
                            d.broken = true;
                        } else {
                            let _ = reply.send(Cmd::Raw(d.reply));
                        }
                    }
                    if !d.data.is_empty() {
                        let n = d.data.len();
                        on_event(Event::Data(d.data));
                        if !reader_flow.produced(n) {
                            return;
                        }
                    }
                    if d.broken {
                        on_event(Event::Data(
                            b"\r\n[Terminax: the server broke the Telnet protocol]\r\n".to_vec(),
                        ));
                        break;
                    }
                }
            });
            on_event(Event::Exit(None));
        })
        .map_err(net)?;

    Ok(TelnetSession {
        stop: Some(stop),
        tx: Some(tx),
        queued,
        flow,
        closed: false,
    })
}

fn closed() -> Error {
    Error::Pty("session is closed".into())
}

impl TerminalSession for TelnetSession {
    fn write(&mut self, data: &[u8]) -> Result<()> {
        let tx = self.tx.as_ref().ok_or_else(closed)?;
        if self.queued.fetch_add(data.len(), Ordering::SeqCst) + data.len() > MAX_QUEUED_INPUT {
            self.queued.fetch_sub(data.len(), Ordering::SeqCst);
            return Err(Error::Pty("the server is not reading its input".into()));
        }
        tx.send(Cmd::Data(data.to_vec())).map_err(|_| closed())
    }

    fn resize(&mut self, size: Size) -> Result<()> {
        if let Some(tx) = &self.tx {
            let _ = tx.send(Cmd::Resize(size));
        }
        Ok(())
    }

    fn ack(&self, n: usize) {
        self.flow.ack(n);
    }

    fn close(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;
        self.tx = None;
        if let Some(s) = self.stop.take() {
            let _ = s.send(true);
        }
        self.flow.close();
    }
}

impl Drop for TelnetSession {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests;
