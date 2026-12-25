# M7-04 RDP core

**Status:** done (2026-12-25)

**Blocked by:** none

- An RDP Profile (host, port 3389, user, domain, password from the Vault, Network Level Authentication on by default) connects through IronRDP (MIT/Apache-2.0): TLS, NLA with CredSSP, the server certificate trusted like a host key (first contact asks, a change is refused).
- The connection is dialled through `net::dial`, so Proxy Routes and Tor apply, and Jump Hosts through an SSH `direct-tcpip` channel.
- Frames are decoded in Rust and sent to the UI as dirty rectangles; keyboard (scancodes, with the layout), mouse and wheel go back. Resizing the Pane resizes the desktop (display control channel) when the server allows it.
- Clipboard text both ways, behind a Profile switch (on by default, off for Burner).

## Acceptance
- Tests against IronRDP's own test server, or a `xrdp` container in CI: login, a frame, a key and a click, resize, and a changed certificate refused.
- A wrong password reports an authentication failure, not a protocol error.
