# M7-06 VNC core

**Status:** done (2026-12-25); still open: CI checks pixels from TigerVNC; each encoding is tested against the in-process server

**Blocked by:** none

- A VNC Profile (host, port 5900, password from the Vault) speaks RFB 3.8 (RFC 6143), written in-house like the Telnet negotiation (ADR 0011): VNC authentication and None, encodings Raw, CopyRect, RRE, Hextile, ZRLE and Tight, plus the DesktopSize pseudo-encoding.
- Dialled through `net::dial` (Proxy Routes, Tor, Jump Hosts) and recommended through an SSH Jump Host, since VNC authentication is weak and the stream is not encrypted; the plaintext warning of Telnet and FTP applies.
- Frames go to the UI as dirty rectangles; keyboard (keysyms) and pointer go back; clipboard text both ways behind a Profile switch.
- Every length and size from the server is checked against limits before allocating.

## Acceptance
- Tests against a TigerVNC or x11vnc container in CI: each encoding, a resize, and a wrong password.
- A fuzz target for the RFB decoder runs in the nightly job.
