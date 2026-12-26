# M5-04 Port forwarding core

**Status:** done (2026-12-25)

**Blocked by:** none

Per ADR 0017, on an SSH Session's connection.
- Local (`-L`): listen on a local address and port. Each accepted connection opens a `direct-tcpip` channel to the target host and port, and bytes are copied both ways until either side closes.
- Remote (`-R`): `tcpip-forward` on the server. Forwarded channels the server opens are accepted only for addresses this Session asked for, and connected to the local target.
- Dynamic (`-D`): a local SOCKS5 server (CONNECT only, no auth, sharing the M5-01 parser) whose connections become `direct-tcpip` channels. Names are resolved by the server, not locally.
- Loopback by default. All interfaces only when the forward says so.
- Each forward reports its state (listening, failed with a reason, stopped) and live connection count. A forward that fails never ends the Session. Closing the Session stops its forwards and closes their listeners at once.
- `Profile.forwards: Vec<Forward>`, started after login. Tauri: `forward_add(session, forward)`, `forward_remove`, `forward_list` for live ones.

## Acceptance
- Unit tests on the SSH fixture: data both ways and large transfers through each kind, a port in use, a refused remote forward, an unrequested forwarded channel refused, and listeners closed after the Session ends (the port can be bound again).
- Interop against the OpenSSH container: `-L` to a service inside it, `-R` reaching a local listener, `-D` used by an HTTP client through SOCKS5.
