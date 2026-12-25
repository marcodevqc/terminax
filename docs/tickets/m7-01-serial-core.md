# M7-01 Serial consoles core

**Status:** done (2026-12-25); still open: the Break test checks it is sent, not that the far end sees it

**Blocked by:** none

- A Serial Profile: port (listed from the system: `COMx` on Windows, `/dev/ttyUSB*`, `/dev/ttyACM*`, `/dev/ttyS*` on Linux), baud rate, data bits, parity, stop bits, flow control (none, RTS/CTS, XON/XOFF), and line ending sent for Enter (CR, LF, CRLF).
- A serial Session behaves like the others: flow control and backpressure from M1, resize is ignored, Ctrl+C goes to the device, and a Break can be sent from the Pane menu.
- Built on the `serialport` crate (MPL-2.0, which GPLv3 allows), reading on a blocking thread like the local PTY.
- Unplugging the device ends the Session with a clear reason, and "Reconnect" waits for it to come back.

## Acceptance
- Tests against a pseudo-terminal pair standing in for a device (`socat` on Linux in CI): settings applied, bytes both ways, Break, and unplug.
- A permission error on Linux says to add the user to the `dialout` (or `uucp`) group.
