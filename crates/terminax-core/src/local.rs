//! Local shell Session over a PTY (ConPTY on Windows).

use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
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

type Master = Arc<Mutex<Option<Box<dyn MasterPty + Send>>>>;

/// Most input that may wait for a shell that is not reading: far above any real paste.
pub const MAX_QUEUED_INPUT: usize = 16 * 1024 * 1024;

#[derive(Default)]
struct InputState {
    queued: AtomicUsize,
    /// Set on close: anything still queued is dropped, never typed into a dying shell.
    discard: AtomicBool,
}

pub struct LocalShell {
    /// `None` once the shell has exited and the PTY is closed.
    master: Master,
    /// Input goes to a writer thread, so a shell that stops reading never blocks the caller.
    input: Option<mpsc::Sender<Vec<u8>>>,
    input_state: Arc<InputState>,
    killer: Box<dyn ChildKiller + Send + Sync>,
    /// The shell's pid and whether it has been reaped, so close can SIGKILL a shell that
    /// ignores SIGHUP without ever signalling a reused pid.
    #[cfg(unix)]
    reaped: Arc<(Mutex<bool>, std::sync::Condvar)>,
    #[cfg(unix)]
    pid: Option<u32>,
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
        // A folder from shell output (OSC 7, restored after a restart) is never a network
        // path: on Windows even looking at one sends the user's credentials to its server.
        match spec.cwd.as_deref().filter(|d| !is_network_path(d)) {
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
        #[cfg(unix)]
        let (pid, reaped) = (
            child.process_id(),
            Arc::new((Mutex::new(false), std::sync::Condvar::new())),
        );
        #[cfg(unix)]
        let waiter_reaped = reaped.clone();
        let mut reader = pair.master.try_clone_reader().map_err(pty_err)?;
        let mut writer = pair.master.take_writer().map_err(pty_err)?;
        let (input, queued) = mpsc::channel::<Vec<u8>>();
        let input_state = Arc::new(InputState::default());
        let writer_state = input_state.clone();
        let (shell_gone, wait_shell_gone) = mpsc::channel::<()>();
        thread::Builder::new()
            .name("pty-writer".into())
            .spawn(move || {
                // Ends when the Session closes (sender dropped) or the PTY goes away.
                for data in queued {
                    let ok = writer_state.discard.load(Ordering::SeqCst)
                        || writer.write_all(&data).and_then(|_| writer.flush()).is_ok();
                    // Counted until written, so a chunk stuck in a blocked write still counts.
                    writer_state.queued.fetch_sub(data.len(), Ordering::SeqCst);
                    if !ok {
                        break;
                    }
                }
                // Dropping portable-pty's Unix writer types "\n" + EOF, which would run a
                // half-typed command; so it is only dropped once the shell is gone.
                let _ = wait_shell_gone.recv();
                drop(writer);
            })
            .map_err(Error::Io)?;

        let master: Master = Arc::new(Mutex::new(Some(pair.master)));
        let (exited, exit_code) = mpsc::channel::<Option<u32>>();
        let waiter_master = master.clone();
        thread::Builder::new()
            .name("pty-waiter".into())
            .spawn(move || {
                // On Unix: wait for the exit without reaping (the pid stays ours as a zombie),
                // then reap under the lock close's SIGKILL checks, so it never hits a reused pid.
                #[cfg(unix)]
                let code = {
                    if let Some(pid) = pid {
                        // SAFETY: `info` is a plain out-parameter; WNOWAIT leaves the child to `wait`.
                        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
                        while unsafe {
                            libc::waitid(
                                libc::P_PID,
                                pid as libc::id_t,
                                &mut info,
                                libc::WEXITED | libc::WNOWAIT,
                            )
                        } != 0
                            && std::io::Error::last_os_error().kind()
                                == std::io::ErrorKind::Interrupted
                        {}
                    }
                    let (gone, cv) = &*waiter_reaped;
                    let mut g = gone.lock().unwrap();
                    let code = child.wait().ok().map(|s| s.exit_code());
                    *g = true;
                    cv.notify_all();
                    code
                };
                #[cfg(not(unix))]
                let code = child.wait().ok().map(|s| s.exit_code());
                // ConPTY keeps the output pipe open after the shell exits; only closing the
                // pseudoconsole lets the reader see EOF. On Unix the reader already has it.
                if cfg!(windows) {
                    waiter_master.lock().unwrap().take();
                }
                let _ = shell_gone.send(());
                let _ = exited.send(code);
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
                on_event(Event::Exit(exit_code.recv().ok().flatten()));
            })
            .map_err(Error::Io)?;

        Ok(Self {
            master,
            input: Some(input),
            input_state,
            killer,
            #[cfg(unix)]
            reaped,
            #[cfg(unix)]
            pid,
            flow,
            closed: false,
        })
    }
}

impl TerminalSession for LocalShell {
    fn write(&mut self, data: &[u8]) -> Result<()> {
        let Some(tx) = &self.input else {
            return Err(Error::Pty("session is closed".into()));
        };
        let queued = &self.input_state.queued;
        if queued.fetch_add(data.len(), Ordering::SeqCst) + data.len() > MAX_QUEUED_INPUT {
            queued.fetch_sub(data.len(), Ordering::SeqCst);
            return Err(Error::Pty("the shell is not reading its input".into()));
        }
        tx.send(data.to_vec())
            .map_err(|_| Error::Pty("session is closed".into()))
    }

    fn resize(&mut self, size: Size) -> Result<()> {
        match self.master.lock().unwrap().as_ref() {
            Some(m) => m.resize(pty_size(size)).map_err(pty_err),
            None => Ok(()), // the shell has exited; nothing to resize
        }
    }

    fn ack(&self, n: usize) {
        self.flow.ack(n);
    }

    fn close(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;
        // Order matters: stop the shell and discard queued input before the writer can go.
        self.input_state.discard.store(true, Ordering::SeqCst);
        // Already-exited children make kill fail; that's fine.
        let _ = self.killer.kill();
        // SIGHUP can be ignored (`trap '' HUP`, nohup) or land while the shell starts up: give
        // it two seconds, then SIGKILL. The flag is checked under the lock the waiter sets it
        // with, so a pid already reaped (and possibly reused) is never signalled.
        #[cfg(unix)]
        if let Some(pid) = self.pid {
            let reaped = self.reaped.clone();
            let _ = thread::Builder::new()
                .name("pty-reaper".into())
                .spawn(move || {
                    let (gone, cv) = &*reaped;
                    let g = cv
                        .wait_timeout_while(
                            gone.lock().unwrap(),
                            std::time::Duration::from_secs(2),
                            |g| !*g,
                        )
                        .unwrap()
                        .0;
                    if !*g {
                        // SAFETY: plain syscall on a pid that is still our unreaped child.
                        unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
                    }
                });
        }
        self.input = None;
        self.flow.close();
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

/// A UNC or device path (`\\server\share`, `//server/share`, `\\?\…`, in any mix of slashes).
pub fn is_network_path(p: &str) -> bool {
    let b = p.as_bytes();
    b.len() >= 2 && matches!(b[0], b'/' | b'\\') && matches!(b[1], b'/' | b'\\')
}

#[cfg(test)]
mod tests {
    #[test]
    fn network_paths_are_never_a_start_folder() {
        for p in [
            "//evil/share",
            "\\\\evil\\share",
            "/\\evil",
            "\\/evil",
            "\\\\?\\UNC\\x",
        ] {
            assert!(super::is_network_path(p), "{p}");
        }
        for p in ["/home/me", "C:\\Users\\me", "C:/Users", "/", "relative"] {
            assert!(!super::is_network_path(p), "{p}");
        }
    }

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

    /// Next event, answering the cursor-position query ConPTY sends at startup the way a
    /// real terminal (xterm.js in the app) does; ConPTY prints nothing until it gets a reply.
    fn recv(sh: &mut LocalShell, rx: &mpsc::Receiver<Event>) -> Option<Event> {
        let e = rx.recv_timeout(Duration::from_millis(100)).ok()?;
        if let Event::Data(d) = &e
            && d.windows(4).any(|w| w == b"\x1b[6n")
        {
            let _ = sh.write(b"\x1b[1;1R");
        }
        Some(e)
    }

    fn read_until(sh: &mut LocalShell, rx: &mpsc::Receiver<Event>, needle: &str) -> bool {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut out = Vec::new();
        while Instant::now() < deadline {
            if let Some(Event::Data(d)) = recv(sh, rx) {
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
        assert!(read_until(&mut sh, &rx, want), "did not see shell output");
        sh.close();
    }

    #[test]
    fn exit_is_reported() {
        let (mut sh, rx) = spawn(plain_shell());
        sh.write(b"exit 3\r").unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if let Some(Event::Exit(code)) = recv(&mut sh, &rx) {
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
            if let Some(Event::Exit(_)) = recv(&mut sh, &rx) {
                return;
            }
        }
        panic!("close did not end the session");
    }

    /// A shell (or the program in it) that ignores SIGHUP still ends when its Pane closes.
    #[cfg(unix)]
    #[test]
    fn close_ends_a_shell_that_ignores_hangup() {
        let (mut sh, rx) = spawn(ShellSpec {
            program: Some("/bin/sh".into()),
            args: vec![
                "-c".into(),
                "trap '' HUP; echo ready; while :; do sleep 1; done".into(),
            ],
            cwd: None,
        });
        assert!(read_until(&mut sh, &rx, "ready"));
        let start = Instant::now();
        sh.close();
        while start.elapsed() < Duration::from_secs(10) {
            if let Some(Event::Exit(_)) = recv(&mut sh, &rx) {
                assert!(
                    start.elapsed() < Duration::from_secs(5),
                    "took {:?}",
                    start.elapsed()
                );
                return;
            }
        }
        panic!("close did not end a shell that ignores SIGHUP");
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
        let too_much = vec![b'x'; MAX_QUEUED_INPUT];
        assert!(sh.write(&too_much).is_err(), "the input queue is bounded");
        sh.close();
        assert!(sh.write(b"x").is_err(), "writes after close are refused");
    }

    /// Closing a tab must never run what was typed but not entered.
    #[cfg(unix)]
    #[test]
    fn close_does_not_run_a_half_typed_command() {
        let dir = std::env::temp_dir().join(format!("terminax-close-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let spec = ShellSpec {
            program: Some("/bin/sh".into()),
            args: vec![],
            cwd: Some(dir.to_string_lossy().into()),
        };
        let (mut sh, rx) = spawn(spec);
        sh.write(b"echo ready-$((1+1))\r").unwrap();
        assert!(read_until(&mut sh, &rx, "ready-2"));
        sh.write(b"touch marker").unwrap(); // no Enter
        thread::sleep(Duration::from_millis(100));
        sh.close();
        drop(sh);
        thread::sleep(Duration::from_millis(500));
        let ran = dir.join("marker").exists();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(!ran, "closing ran the half-typed command");
    }

    #[cfg(unix)]
    fn thread_sleep_us(us: u64) {
        std::thread::sleep(Duration::from_micros(us));
    }
}
