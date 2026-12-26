# M4-02 Telnet Session

**Status:** done (2026-12-24)

**Blocked by:** M4-01

A terminal-style Session over Telnet, per ADR 0011.
- Implements the terminal Session trait in `terminax-core`: connect, stream bytes, write bytes, resize (NAWS), close, status. Flow control as for SSH (the UI acknowledges, the core pauses reading).
- Option negotiation: accept BINARY, SUPPRESS-GO-AHEAD, ECHO (server), NAWS and TERMINAL-TYPE; refuse the rest without loops; `IAC` escaping both ways; `CR NUL` for a bare CR.
- Every connect shows a warning before any byte is sent: "Telnet is not encrypted: anyone on the network path can read everything, including your password." Connect or Cancel; "Don't ask again for this Profile" is offered, never a global switch.
- Connection errors in plain words (refused, timed out, host not found), with Retry, as SSH does.

## Acceptance
- Unit tests over a scripted server: each accepted option, a refused option, NAWS re-sent on resize, `IAC IAC` round trip, an endless subnegotiation is cut off at 1 KiB and the Session closes, random byte streams never panic (a short property test).
- Interop: logs in to the `telnetd` container (M4-09) and runs `vim` and `htop` with correct size after a resize.
