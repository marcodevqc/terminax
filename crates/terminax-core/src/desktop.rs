//! Remote desktops (RDP, VNC): the input the Pane sends and one handle for either Session.

use crate::{rdp, vnc};

/// What the Pane sends: DOM events, as the protocols need them.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Input {
    /// A key: `code` is its position (RDP sends scancodes), `key` what it types (VNC sends keysyms).
    Key {
        code: String,
        #[serde(default)]
        key: String,
        down: bool,
    },
    /// Text no key gives (an IME, a dead key's result).
    Text {
        text: String,
    },
    Move {
        x: u16,
        y: u16,
    },
    /// 0 left, 1 middle, 2 right, 3 back, 4 forward: the DOM's `MouseEvent.button`.
    Button {
        button: u8,
        down: bool,
    },
    /// Wheel turned, in RDP units (120 per notch); positive is up or right.
    Wheel {
        vertical: bool,
        units: i16,
    },
    /// The Pane's size: RDP asks the server for it; VNC keeps its size and the Pane scales.
    Resize {
        w: u16,
        h: u16,
    },
    Clipboard {
        text: String,
    },
    CtrlAltDel,
    /// Focus left the Pane: let go of every key and button held.
    ReleaseAll,
}

pub enum Desktop {
    Rdp(rdp::RdpSession),
    Vnc(vnc::VncSession),
}

impl Desktop {
    pub fn send(&self, i: Input) {
        match self {
            Desktop::Rdp(s) => s.send(i),
            Desktop::Vnc(s) => s.send(i),
        }
    }

    /// The Pane drew the last frame.
    pub fn ack(&self) {
        match self {
            Desktop::Rdp(s) => s.ack(),
            Desktop::Vnc(s) => s.ack(),
        }
    }

    pub fn close(&self) {
        match self {
            Desktop::Rdp(s) => s.close(),
            Desktop::Vnc(s) => s.close(),
        }
    }
}
