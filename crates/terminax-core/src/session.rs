//! The terminal Session seam. Every terminal-style protocol (local shell now, SSH and Telnet
//! later) implements [`TerminalSession`]; the UI never knows which one it is talking to.

use crate::Result;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct Size {
    pub cols: u16,
    pub rows: u16,
}

/// What a Session reports back. Raw bytes are never decoded: a multibyte character may be
/// split across two `Data` events and the terminal emulator reassembles it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Data(Vec<u8>),
    /// The Session ended. `None` when the exit code is unknown (e.g. killed).
    Exit(Option<u32>),
}

pub trait TerminalSession: Send {
    fn write(&mut self, data: &[u8]) -> Result<()>;
    fn resize(&mut self, size: Size) -> Result<()>;
    /// The UI has finished parsing `n` bytes of output (see [`crate::flow::Flow`]).
    fn ack(&self, n: usize);
    /// End the Session. Idempotent.
    fn close(&mut self);
    /// A serial line's Break (M7-01); other Sessions have none.
    fn send_break(&self) -> Result<()> {
        Err(crate::Error::Config(
            "Only a serial Session has a Break".into(),
        ))
    }
    /// What Enter sends on a serial line; other Sessions ignore it.
    fn set_line_ending(&mut self, _enter: crate::serial::LineEnding) {}
}
