//! Local shell Session over a PTY (ConPTY on Windows).

use std::io::{Read, Write};
use std::sync::Arc;
use std::sync::mpsc;
use std::thread;

use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};

use crate::flow::Flow;
use crate::session::{Event, Size, TerminalSession};
use crate::{Error, Result};

/// Which shell to start. `program: None` means the platform default.
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ShellSpec {
    pub program: Option<String>,
    pub args: Vec<String>,
    pub cwd: Option<String>,
}

pub struct LocalShell {
    master: Box<dyn MasterPty + Send>,
    /// Input goes to a writer thread, so a shell that stops reading never blocks the caller.
    input: Option<mpsc::Sender<Vec<u8>>>,
    killer: Box<dyn ChildKiller + Send + Sync>,
    flow: Arc<Flow>,
    closed: bool,
}

fn pty_err(e: impl std::fmt::Display) -> Error {
    Error::Pty(e.to_string())
}

fn pty_size(s: Size) -> PtySize {
    PtySize {
        cols: s.cols.max(1),
        rows: s.rows.max(1),
        pixel_width: 0,
        pixel_height: 0,
    }
}

impl LocalShell {
    /// Spawn the shell. `on_event` runs on a dedicated reader thread.
    pub fn spawn(
        spec: &ShellSpec,
        size: Size,
        flow: Arc<Flow>,
        mut on_event: impl FnMut(Event) + Send + 'static,
    ) -> Result<Self> {
        let pair = native_pty_system()
            .openpty(pty_size(size))
            .map_err(pty_err)?;
        let mut cmd = match &spec.program {
            Some(p) => {
                let mut c = CommandBuilder::new(p);
                c.args(&spec.args);
                c
            }
            None => default_shell(),
        };
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env("TERM_PROGRAM", "Terminax");
        cmd.env("TERM_PROGRAM_VERSION", env!("CARGO_PKG_VERSION"));
        match &spec.cwd {
            Some(d) => cmd.cwd(d),
            None => {
                if let Some(home) = home_dir() {
                    cmd.cwd(home)
                }
            }
        }

        let mut child = pair.slave.spawn_command(cmd).map_err(pty_err)?;
        // The slave must be dropped here, or the reader never sees EOF when the shell exits.
        drop(pair.slave);
        let killer = child.clone_killer();
        let mut reader = pair.master.try_clone_reader().map_err(pty_err)?;
        let mut writer = pair.master.take_writer().map_err(pty_err)?;
        let (input, queued) = mpsc::channel::<Vec<u8>>();
        thread::Builder::new()
            .name("pty-writer".into())
            .spawn(move || {
                // Ends when the Session closes (sender dropped) or the PTY goes away.
                for data in queued {
                    if writer
                        .write_all(&data)
                        .and_then(|_| writer.flush())
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .map_err(Error::Io)?;

        let reader_flow = flow.clone();
        thread::Builder::new()
            .name("pty-reader".into())
            .spawn(move || {
                let mut buf = vec![0u8; 64 * 1024];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            on_event(Event::Data(buf[..n].to_vec()));
                            if !reader_flow.produced(n) {
                                break;
                            }
                        }
                    }
                }
                let code = child.wait().ok().map(|s| s.exit_code());
                on_event(Event::Exit(code));
            })
            .map_err(Error::Io)?;

        Ok(Self {
            master: pair.master,
            input: Some(input),
            killer,
            flow,
            closed: false,
        })
    }
}

impl TerminalSession for LocalShell {
    fn write(&mut self, data: &[u8]) -> Result<()> {
        self.input
            .as_ref()
            .and_then(|tx| tx.send(data.to_vec()).ok())
            .ok_or_else(|| Error::Pty("session is closed".into()))
    }

    fn resize(&mut self, size: Size) -> Result<()> {
        self.master.resize(pty_size(size)).map_err(pty_err)
    }

    fn ack(&self, n: usize) {
        self.flow.ack(n);
    }

    fn close(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;
        self.input = None;
        self.flow.close();
        // Already-exited children make kill fail; that's fine.
        let _ = self.killer.kill();
    }
}

impl Drop for LocalShell {
    fn drop(&mut self) {
        self.close();
    }
}

fn home_dir() -> Option<std::path::PathBuf> {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(var).map(Into::into)
}

#[cfg(unix)]
fn default_shell() -> CommandBuilder {
    // portable-pty resolves the user's login shell from $SHELL / passwd.
    CommandBuilder::new_default_prog()
}

#[cfg(windows)]
fn default_shell() -> CommandBuilder {
    for exe in ["pwsh.exe", "powershell.exe"] {
        if let Some(path) = find_in_path(exe) {
            let mut c = CommandBuilder::new(path);
            c.arg("-NoLogo");
            return c;
        }
    }
    CommandBuilder::new_default_prog() // %COMSPEC%, i.e. cmd.exe
}

#[cfg(windows)]
fn find_in_path(exe: &str) -> Option<std::path::PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|d| d.join(exe))
        .find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    fn spawn(spec: ShellSpec) -> (LocalShell, mpsc::Receiver<Event>) {
        let (tx, rx) = mpsc::channel();
        let flow = Arc::new(Flow::default());
        let sh = LocalShell::spawn(&spec, Size { cols: 80, rows: 24 }, flow.clone(), move |e| {
            if let Event::Data(d) = &e {
                flow.ack(d.len());
            }
            let _ = tx.send(e);
        })
        .expect("spawn");
        (sh, rx)
    }

    fn read_until(rx: &mpsc::Receiver<Event>, needle: &str) -> bool {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut out = Vec::new();
        while Instant::now() < deadline {
            if let Ok(Event::Data(d)) = rx.recv_timeout(Duration::from_millis(100)) {
                out.extend(d);
                if String::from_utf8_lossy(&out).contains(needle) {
                    return true;
                }
            }
        }
        false
    }

    #[cfg(unix)]
    fn plain_shell() -> ShellSpec {
        ShellSpec {
            program: Some("/bin/sh".into()),
            ..Default::default()
        }
    }
    #[cfg(windows)]
    fn plain_shell() -> ShellSpec {
        ShellSpec {
            program: Some("cmd.exe".into()),
            args: vec!["/Q".into()],
            ..Default::default()
        }
    }

    #[test]
    fn echo_round_trip() {
        // The expected text never appears in the typed input, so seeing it proves the shell ran it.
        #[cfg(unix)]
        let (cmd, want) = (&b"echo terminax-$((6*7))\r"[..], "terminax-42");
        #[cfg(windows)]
        let (cmd, want) = (&b"echo terminax-%OS%\r"[..], "terminax-Windows_NT");
        let (mut sh, rx) = spawn(plain_shell());
        sh.write(cmd).unwrap();
        assert!(read_until(&rx, want), "did not see shell output");
        sh.close();
    }

    #[test]
    fn exit_is_reported() {
        let (mut sh, rx) = spawn(plain_shell());
        sh.write(b"exit 3\r").unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if let Ok(Event::Exit(code)) = rx.recv_timeout(Duration::from_millis(100)) {
                #[cfg(unix)]
                assert_eq!(code, Some(3));
                let _ = code;
                return;
            }
        }
        panic!("no exit event");
    }

    #[test]
    fn close_ends_the_session() {
        let (mut sh, rx) = spawn(plain_shell());
        sh.close();
        sh.close(); // idempotent
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if let Ok(Event::Exit(_)) = rx.recv_timeout(Duration::from_millis(100)) {
                return;
            }
        }
        panic!("close did not end the session");
    }

    #[test]
    fn resize_is_accepted() {
        let (mut sh, _rx) = spawn(plain_shell());
        sh.resize(Size {
            cols: 120,
            rows: 40,
        })
        .unwrap();
        sh.resize(Size { cols: 0, rows: 0 }).unwrap(); // clamped, never panics
    }

    /// A slow UI must hold the reader back: unacked bytes stay near the high-water mark
    /// while 32 MB stream through, instead of piling up in memory.
    #[cfg(unix)]
    #[test]
    fn backpressure_bounds_unacked_bytes() {
        let flow = Arc::new(Flow::default());
        let (tx, rx) = mpsc::channel::<usize>();
        let spec = ShellSpec {
            program: Some("/bin/sh".into()),
            args: vec!["-c".into(), "head -c 33554432 /dev/zero".into()],
            cwd: None,
        };
        let peak = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (f2, p2) = (flow.clone(), peak.clone());
        let _sh = LocalShell::spawn(&spec, Size { cols: 80, rows: 24 }, flow.clone(), move |e| {
            if let Event::Data(d) = e {
                p2.fetch_max(f2.unacked() + d.len(), std::sync::atomic::Ordering::Relaxed);
                let _ = tx.send(d.len());
            }
        })
        .unwrap();
        let mut total = 0;
        while total < 33_554_432 {
            let n = rx
                .recv_timeout(Duration::from_secs(10))
                .expect("stream stalled");
            total += n;
            thread_sleep_us(20); // a UI slower than the PTY
            flow.ack(n);
        }
        let peak = peak.load(std::sync::atomic::Ordering::Relaxed);
        assert!(
            peak <= crate::flow::HIGH_WATER + 64 * 1024,
            "unacked peaked at {peak} bytes"
        );
    }

    /// Ctrl+C during a flood ends it quickly even while the UI lags (spec: within 200 ms).
    #[cfg(unix)]
    #[test]
    fn ctrl_c_stops_a_flood() {
        let flow = Arc::new(Flow::default());
        let (tx, rx) = mpsc::channel();
        let spec = ShellSpec {
            program: Some("/bin/sh".into()),
            args: vec!["-c".into(), "exec yes terminax".into()],
            cwd: None,
        };
        let f2 = flow.clone();
        let mut sh =
            LocalShell::spawn(&spec, Size { cols: 80, rows: 24 }, flow.clone(), move |e| {
                if let Event::Data(d) = &e {
                    f2.ack(d.len());
                }
                let _ = tx.send(e);
            })
            .unwrap();
        // Let the flood get going.
        let start = Instant::now();
        let mut seen = 0;
        while seen < 4 * 1024 * 1024 && start.elapsed() < Duration::from_secs(10) {
            if let Ok(Event::Data(d)) = rx.recv_timeout(Duration::from_millis(100)) {
                seen += d.len();
            }
        }
        sh.write(b"\x03").unwrap();
        let sent = Instant::now();
        loop {
            match rx
                .recv_timeout(Duration::from_secs(5))
                .expect("no exit after Ctrl+C")
            {
                Event::Exit(_) => break,
                Event::Data(_) => {}
            }
        }
        let took = sent.elapsed();
        assert!(took < Duration::from_millis(200), "Ctrl+C took {took:?}");
    }

    /// A program that never reads its input must not block the caller, even for a huge paste.
    #[cfg(unix)]
    #[test]
    fn write_never_blocks_on_a_stalled_shell() {
        let spec = ShellSpec {
            program: Some("/bin/sh".into()),
            args: vec!["-c".into(), "exec sleep 30".into()],
            cwd: None,
        };
        let mut sh = LocalShell::spawn(
            &spec,
            Size { cols: 80, rows: 24 },
            Arc::new(Flow::default()),
            |_| {},
        )
        .unwrap();
        let start = Instant::now();
        sh.write(&vec![b'x'; 4 * 1024 * 1024]).unwrap();
        assert!(
            start.elapsed() < Duration::from_millis(200),
            "write blocked"
        );
        sh.close();
        assert!(sh.write(b"x").is_err(), "writes after close are refused");
    }

    #[cfg(unix)]
    fn thread_sleep_us(us: u64) {
        std::thread::sleep(Duration::from_micros(us));
    }
}
