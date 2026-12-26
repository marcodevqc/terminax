# M7-03 X11 forwarding

**Status:** done (2026-12-25)

**Blocked by:** none

- A Profile option "Forward X11" (and "trusted", off by default). The Session asks the server for X11 forwarding with a fake MIT-MAGIC-COOKIE; each X11 channel the server opens is checked against it, and the real cookie of the local display replaces it before the bytes reach the local X server.
- Linux: the local display from `DISPLAY` (Unix socket `/tmp/.X11-unix/Xn`, or TCP), with its cookie from `xauth`/`XAUTHORITY`; Wayland sessions use XWayland's display. Windows: an X server the user runs (VcXsrv, Xming, or WSLg's), found at `localhost:0` or a display set in Settings. No embedded X server (spec).
- An X11 channel the server opens when the Session did not ask for forwarding is refused.
- The status bar shows "X11" while forwarding, and the number of open windows' channels.

## Acceptance
- Interop test: `xeyes` or `xclock` run over SSH on the OpenSSH container reaches a headless X server (Xvfb) here, and a channel with the wrong cookie is refused.
- No local listening port is opened (the server listens on its side).
