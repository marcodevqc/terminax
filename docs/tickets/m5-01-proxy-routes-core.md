# M5-01 Proxy Routes core: one dial seam and SOCKS5

**Status:** done (2026-12-25)

**Blocked by:** none (M4 has landed)

Per ADR 0013, in `terminax-core`.
- `net::dial(route, host, port) -> Stream` (`AsyncRead + AsyncWrite + Unpin + Send`), with the 15 s connect timeout the protocols use today. `Route` is `Direct`, `Socks5 { host, port, user }` (password from the Vault) or `Tor` (wired in M5-02).
- SSH (`ssh.rs`, through `client::connect_stream`), FTP and FTPS (`ftp.rs` `tcp` and `passive`) and Telnet (`telnet.rs`) dial only through it. No other `TcpStream::connect` is left in the core outside tests, and a test enforces that.
- SOCKS5 client in-house: no-auth and username/password (RFC 1929). The host is sent as a domain name (address type 3), or as an address when the Profile names one. Every reply field is checked, and a short read, an unknown version or a refused request is a clear `Failure::Unreachable` that names the proxy.
- `Profile.route`: `direct` (default, so every saved Profile still opens), `socks5` with host, port and optional user, or `tor`. `validate()` checks the proxy's host and port as it checks the Profile's.
- With Jump Hosts, the route applies to the first hop only.

## Acceptance
- Unit tests against an in-process SOCKS5 server: no-auth and password logins, a wrong password, a refused CONNECT, truncated and hostile replies (never a panic, never a hang past the timeout).
- A test that a routed connection makes no local name lookup: the server receives address type 3 with the name.
- A Vault from before M5 opens with every Profile `direct` (the M3 fixture, extended).
