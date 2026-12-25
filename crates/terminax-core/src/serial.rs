//! Serial consoles (M7-01): a device on a COM port or `/dev/tty*` as a terminal Session. Reads
//! on a blocking thread like the local PTY, with the same flow control; writes go through a
//! queue so a device holding off with RTS/CTS or XOFF never blocks the UI.

use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serialport::{ClearBuffer, SerialPort};

use crate::flow::Flow;
use crate::session::{Event, Size, TerminalSession};
use crate::{Error, Result};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Parity {
    #[default]
    None,
    Odd,
    Even,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FlowControl {
    #[default]
    None,
    RtsCts,
    XonXoff,
}

/// What Enter sends.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LineEnding {
    #[default]
    Cr,
    Lf,
    CrLf,
}

/// A Serial Profile's settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SerialSpec {
    pub port: String,
    pub baud: u32,
    pub data_bits: u8,
    pub parity: Parity,
    pub stop_bits: u8,
    pub flow: FlowControl,
    pub enter: LineEnding,
}

impl Default for SerialSpec {
    fn default() -> Self {
        Self {
            port: String::new(),
            baud: 115_200,
            data_bits: 8,
            parity: Parity::None,
            stop_bits: 1,
            flow: FlowControl::None,
            enter: LineEnding::Cr,
        }
    }
}

impl SerialSpec {
    pub fn validate(&self) -> Result<()> {
        let bad = |m: &str| Err(Error::Config(format!("serial: {m}")));
        if self.port.trim().is_empty() {
            return bad("choose a port");
        }
        if !port_ok(&self.port) {
            return bad("the port must be a device under /dev/ or COM1 to COM999");
        }
        if !(50..=12_000_000).contains(&self.baud) {
            return bad("the baud rate must be between 50 and 12000000");
        }
        if !(5..=8).contains(&self.data_bits) {
            return bad("data bits must be 5, 6, 7 or 8");
        }
        if !(1..=2).contains(&self.stop_bits) {
            return bad("stop bits must be 1 or 2");
        }
        Ok(())
    }

    /// `115200 8N1`, as the status bar shows it.
    pub fn summary(&self) -> String {
        let p = match self.parity {
            Parity::None => 'N',
            Parity::Odd => 'O',
            Parity::Even => 'E',
        };
        format!("{} {}{}{}", self.baud, self.data_bits, p, self.stop_bits)
    }
}

/// A port the system offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PortInfo {
    pub name: String,
    /// "USB serial (FTDI)", or empty.
    pub description: String,
}

/// The serial ports on this machine, USB adapters first.
pub fn ports() -> Vec<PortInfo> {
    let mut out: Vec<PortInfo> = serialport::available_ports()
        .unwrap_or_default()
        .into_iter()
        .map(|p| PortInfo {
            description: match p.port_type {
                serialport::SerialPortType::UsbPort(u) => {
                    let what = [u.manufacturer, u.product]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join(" ");
                    if what.is_empty() {
                        "USB serial".into()
                    } else {
                        format!("USB serial ({what})")
                    }
                }
                serialport::SerialPortType::BluetoothPort => "Bluetooth".into(),
                _ => String::new(),
            },
            name: p.port_name,
        })
        .collect();
    // Without libudev the list can miss USB adapters: look for them by name too.
    #[cfg(target_os = "linux")]
    if let Ok(dir) = std::fs::read_dir("/dev") {
        for e in dir.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if (n.starts_with("ttyUSB") || n.starts_with("ttyACM"))
                && !out.iter().any(|p| p.name.ends_with(&n))
            {
                out.push(PortInfo {
                    name: format!("/dev/{n}"),
                    description: "USB serial".into(),
                });
            }
        }
    }
    out.sort_by_key(|p| (!p.description.starts_with("USB"), p.name.clone()));
    out
}

/// Why opening `port` failed, in words that say what to do.
fn open_error(port: &str, e: serialport::Error) -> Error {
    let msg = match e.kind {
        serialport::ErrorKind::Io(std::io::ErrorKind::PermissionDenied) if cfg!(unix) => format!(
            "No permission to open {port}. Add your user to the dialout group (uucp on Arch and \
             Fedora), e.g. `sudo usermod -aG dialout $USER`, then log out and back in."
        ),
        serialport::ErrorKind::NoDevice
        | serialport::ErrorKind::Io(std::io::ErrorKind::NotFound) => {
            format!("{port} is not there. Is the device plugged in?")
        }
        _ if e.description.contains("busy") || e.description.contains("Access is denied") => {
            format!("{port} is in use by another program.")
        }
        _ => format!("Could not open {port}: {}", e.description),
    };
    Error::Config(msg)
}

#[derive(Default)]
struct Shared {
    queued: AtomicUsize,
    closed: AtomicBool,
}

pub struct SerialSession {
    port: Box<dyn SerialPort>,
    input: Option<mpsc::Sender<Vec<u8>>>,
    shared: Arc<Shared>,
    enter: LineEnding,
    flow: Arc<Flow>,
}

/// How long a read waits before checking whether the Session was closed.
const POLL: Duration = Duration::from_millis(100);

impl SerialSession {
    pub fn open(
        spec: &SerialSpec,
        flow: Arc<Flow>,
        on_event: impl Fn(Event) + Send + 'static,
    ) -> Result<Self> {
        spec.validate()?;
        let port = serialport::new(&spec.port, spec.baud)
            .data_bits(match spec.data_bits {
                5 => serialport::DataBits::Five,
                6 => serialport::DataBits::Six,
                7 => serialport::DataBits::Seven,
                _ => serialport::DataBits::Eight,
            })
            .parity(match spec.parity {
                Parity::None => serialport::Parity::None,
                Parity::Odd => serialport::Parity::Odd,
                Parity::Even => serialport::Parity::Even,
            })
            .stop_bits(if spec.stop_bits == 2 {
                serialport::StopBits::Two
            } else {
                serialport::StopBits::One
            })
            .flow_control(match spec.flow {
                FlowControl::None => serialport::FlowControl::None,
                FlowControl::RtsCts => serialport::FlowControl::Hardware,
                FlowControl::XonXoff => serialport::FlowControl::Software,
            })
            .timeout(POLL)
            .open()
            .map_err(|e| open_error(&spec.port, e))?;
        let _ = port.clear(ClearBuffer::All);
        let mut reader = port.try_clone().map_err(|e| open_error(&spec.port, e))?;
        let mut writer = port.try_clone().map_err(|e| open_error(&spec.port, e))?;
        // Writes wait as long as the device holds off: a long timeout, checked against close.
        let _ = writer.set_timeout(Duration::from_secs(3600));
        let shared = Arc::new(Shared::default());

        let (input, queued) = mpsc::channel::<Vec<u8>>();
        let ws = shared.clone();
        thread::Builder::new()
            .name("serial-writer".into())
            .spawn(move || {
                for data in queued {
                    let ok = ws.closed.load(Ordering::SeqCst)
                        || writer.write_all(&data).and_then(|_| writer.flush()).is_ok();
                    ws.queued.fetch_sub(data.len(), Ordering::SeqCst);
                    if !ok {
                        break;
                    }
                }
            })
            .map_err(Error::Io)?;

        let rs = shared.clone();
        let rflow = flow.clone();
        let name = spec.port.clone();
        thread::Builder::new()
            .name("serial-reader".into())
            .spawn(move || {
                let mut buf = vec![0u8; 16 * 1024];
                let why = loop {
                    if rs.closed.load(Ordering::SeqCst) {
                        break None;
                    }
                    match reader.read(&mut buf) {
                        Ok(0) => break Some("the device stopped answering".to_owned()),
                        Ok(n) => {
                            on_event(Event::Data(buf[..n].to_vec()));
                            if !rflow.produced(n) {
                                break None;
                            }
                        }
                        Err(e)
                            if matches!(
                                e.kind(),
                                std::io::ErrorKind::TimedOut
                                    | std::io::ErrorKind::Interrupted
                                    | std::io::ErrorKind::WouldBlock
                            ) => {}
                        Err(e) => break Some(format!("{name} went away ({e}): unplugged?")),
                    }
                };
                if let Some(why) = why.filter(|_| !rs.closed.load(Ordering::SeqCst)) {
                    on_event(Event::Data(format!("\r\n\x1b[2m{why}\x1b[0m").into_bytes()));
                }
                on_event(Event::Exit(None));
            })
            .map_err(Error::Io)?;

        Ok(Self {
            port,
            input: Some(input),
            shared,
            enter: spec.enter,
            flow,
        })
    }
}

/// A device path, never a file or network path: an imported `\\host\share` would make Windows
/// connect out over SMB. `/dev/...` without `..`, or `COMn` (optionally `\\.\COMn`).
pub fn port_ok(port: &str) -> bool {
    // A backslash is a separator on Windows: `/dev/x\..\..\UNC\host` would leave /dev/.
    if port.len() > 256
        || port.contains('\\') && !port.starts_with(r"\\.\")
        || port.chars().any(char::is_control)
    {
        return false;
    }
    if let Some(rest) = port.strip_prefix("/dev/") {
        return !rest.is_empty()
            && rest
                .split('/')
                .all(|c| !c.is_empty() && c != "." && c != "..");
    }
    let b = port.strip_prefix(r"\\.\").unwrap_or(port).as_bytes();
    (4..=6).contains(&b.len())
        && b[..3].eq_ignore_ascii_case(b"com")
        && b[3] != b'0'
        && b[3..].iter().all(u8::is_ascii_digit)
}

/// Enter (a carriage return from the terminal) as the device wants it.
fn translate(data: &[u8], enter: LineEnding) -> Vec<u8> {
    let with: &[u8] = match enter {
        LineEnding::Cr => return data.to_vec(),
        LineEnding::Lf => b"\n",
        LineEnding::CrLf => b"\r\n",
    };
    let mut out = Vec::with_capacity(data.len() + 8);
    for &b in data {
        if b == b'\r' {
            out.extend_from_slice(with)
        } else {
            out.push(b)
        }
    }
    out
}

impl TerminalSession for SerialSession {
    fn write(&mut self, data: &[u8]) -> Result<()> {
        let Some(tx) = &self.input else {
            return Err(Error::Pty("session is closed".into()));
        };
        let data = translate(data, self.enter);
        let q = &self.shared.queued;
        if q.fetch_add(data.len(), Ordering::SeqCst) + data.len() > crate::local::MAX_QUEUED_INPUT {
            q.fetch_sub(data.len(), Ordering::SeqCst);
            return Err(Error::Pty("the device is not reading its input".into()));
        }
        let n = data.len();
        tx.send(data).map_err(|_| {
            q.fetch_sub(n, Ordering::SeqCst);
            Error::Pty("session is closed".into())
        })
    }

    /// A serial line has no window size.
    fn resize(&mut self, _size: Size) -> Result<()> {
        Ok(())
    }

    fn ack(&self, n: usize) {
        self.flow.ack(n);
    }

    /// Holds the line in the break state for 250 ms, as a terminal's Break key does. Returns
    /// once the break has started, so no caller waits the 250 ms.
    fn send_break(&self) -> Result<()> {
        let io = |e: serialport::Error| {
            Error::Config(format!("Could not send a Break: {}", e.description))
        };
        let port = self.port.try_clone().map_err(io)?;
        port.set_break().map_err(io)?;
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(250));
            let _ = port.clear_break();
        });
        Ok(())
    }

    fn set_line_ending(&mut self, enter: LineEnding) {
        self.enter = enter;
    }

    fn close(&mut self) {
        self.shared.closed.store(true, Ordering::SeqCst);
        self.input = None;
        self.flow.close();
    }
}

impl Drop for SerialSession {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::process::{Child, Command, Stdio};

    /// A pseudo-terminal pair standing in for a device: we open `a`, the "device" is `b`.
    struct Pair {
        socat: Child,
        a: String,
        b: String,
    }

    fn pair(name: &str) -> Option<Pair> {
        let dir =
            std::env::temp_dir().join(format!("terminax-serial-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (
            dir.join("a").display().to_string(),
            dir.join("b").display().to_string(),
        );
        let socat = Command::new("socat")
            .args([
                format!("pty,raw,echo=0,link={a}"),
                format!("pty,raw,echo=0,link={b}"),
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        for _ in 0..50 {
            if std::path::Path::new(&a).exists() && std::path::Path::new(&b).exists() {
                // Opened by its /dev/pts path: a port must be a device (port_ok).
                let a = std::fs::canonicalize(&a).ok()?.display().to_string();
                return Some(Pair { socat, a, b });
            }
            thread::sleep(Duration::from_millis(50));
        }
        None
    }

    /// Without socat the pty tests skip, except in CI, which installs it (M7-08).
    fn skipped() {
        assert!(
            std::env::var_os("CI").is_none() || !cfg!(target_os = "linux"),
            "socat is missing in CI"
        );
        eprintln!("socat not installed: skipped");
    }

    fn device(path: &str) -> std::fs::File {
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .unwrap()
    }

    #[test]
    fn only_device_paths_are_ports() {
        for ok in [
            "/dev/ttyUSB0",
            "/dev/serial/by-id/usb-FTDI-if00",
            "COM3",
            "com10",
            r"\\.\COM12",
            "/dev/cu.usbserial-1",
        ] {
            assert!(port_ok(ok), "{ok}");
        }
        for bad in [
            r"\\host\share",
            r"\\?\UNC\host\x",
            r"UNC\host\share",
            "/etc/passwd",
            "/dev/../etc/shadow",
            "/dev/",
            "COM",
            "COM0",
            "COM1234",
            "C:\\x",
            "tty\n",
            "//host/share",
            r"/dev/x\..\..\UNC\host\share",
            r"\\.\COM1\..\x",
            "éé",
            "aaé",
            "😀",
            "coé1",
        ] {
            assert!(!port_ok(bad), "{bad}");
        }
    }

    type Got = Arc<std::sync::Mutex<Vec<u8>>>;

    fn collect() -> (Got, Arc<AtomicBool>, impl Fn(Event) + Send + 'static) {
        let got = Arc::new(std::sync::Mutex::new(Vec::new()));
        let ended = Arc::new(AtomicBool::new(false));
        let (g, e) = (got.clone(), ended.clone());
        (got, ended, move |ev| match ev {
            Event::Data(d) => g.lock().unwrap().extend(d),
            Event::Exit(_) => e.store(true, Ordering::SeqCst),
        })
    }

    fn wait(mut f: impl FnMut() -> bool) -> bool {
        (0..100).any(|_| f() || (thread::sleep(Duration::from_millis(30)), false).1)
    }

    #[test]
    fn bytes_go_both_ways_with_settings_applied_and_enter_translated() {
        let Some(mut p) = pair("both") else {
            skipped();
            return;
        };
        let spec = SerialSpec {
            port: p.a.clone(),
            baud: 9600,
            data_bits: 7,
            parity: Parity::Even,
            stop_bits: 2,
            enter: LineEnding::CrLf,
            ..Default::default()
        };
        let flow = Arc::new(Flow::default());
        let (got, _, on) = collect();
        let mut s = SerialSession::open(&spec, flow, on).unwrap();
        let mut dev = device(&p.b);
        dev.write_all(b"login: ").unwrap();
        assert!(wait(|| got.lock().unwrap().as_slice() == b"login: "));
        s.write(b"root\r").unwrap();
        let mut buf = [0u8; 6];
        dev.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"root\r\n");
        // The settings reached the line: read back from its termios.
        // A Linux pty forces 8 data bits and no parity, so those two are checked on hardware only.
        assert_eq!(s.port.stop_bits().unwrap(), serialport::StopBits::Two);
        assert_eq!(s.port.baud_rate().unwrap(), 9600);
        // Exclusive: a second program cannot open the device under us.
        assert!(std::fs::OpenOptions::new().read(true).open(&p.a).is_err());
        assert!(s.send_break().is_ok() || cfg!(not(target_os = "linux")));
        s.close();
        let _ = p.socat.kill();
    }

    #[test]
    fn unplugging_ends_the_session_with_a_reason() {
        let Some(mut p) = pair("unplug") else {
            skipped();
            return;
        };
        let spec = SerialSpec {
            port: p.a.clone(),
            ..Default::default()
        };
        let (got, ended, on) = collect();
        let _s = SerialSession::open(&spec, Arc::new(Flow::default()), on).unwrap();
        p.socat.kill().unwrap();
        let _ = p.socat.wait();
        assert!(wait(|| ended.load(Ordering::SeqCst)), "the Session ended");
        let text = String::from_utf8_lossy(&got.lock().unwrap()).into_owned();
        assert!(
            text.contains("unplugged") || text.contains("stopped answering"),
            "{text}"
        );
    }

    #[test]
    fn a_missing_port_says_so_and_bad_settings_are_refused() {
        let spec = SerialSpec {
            port: "/dev/ttyUSB-terminax-none".into(),
            ..Default::default()
        };
        let err = SerialSession::open(&spec, Arc::new(Flow::default()), |_| {})
            .err()
            .unwrap()
            .to_string();
        assert!(err.contains("not there"), "{err}");
        assert!(
            SerialSpec {
                data_bits: 9,
                ..spec.clone()
            }
            .validate()
            .is_err()
        );
        assert!(
            SerialSpec {
                baud: 0,
                ..spec.clone()
            }
            .validate()
            .is_err()
        );
        assert_eq!(
            SerialSpec {
                port: "x".into(),
                ..Default::default()
            }
            .summary(),
            "115200 8N1"
        );
        assert_eq!(translate(b"a\rb", LineEnding::Lf), b"a\nb");
    }
}
