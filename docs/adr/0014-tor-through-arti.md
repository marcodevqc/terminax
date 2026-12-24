# Tor through arti, started on first use, one circuit family per Profile

A Proxy Route can be Tor. Tor runs in-process through `arti-client` (MIT or Apache-2.0), wrapped by the `terminax-tor` crate the spec reserved. It exposes `connect(host, port, isolation)` to the dial function (ADR 0013), which keeps the rest of the core free of arti's types. Tor starts only when the first Session on a Tor route opens, never at app start (ADR 0004), and its bootstrap progress shows in that Session's connecting overlay. Each Profile gets its own isolation token, so Sessions to different Profiles never share a circuit and an exit relay cannot link them. Sessions of the same Profile may share one. arti keeps its directory cache and guard state in the app's data folder under `tor/`. These files hold relay lists and the chosen guards, never a destination, so a stolen laptop still reveals no host. Instead of the built-in client, a route can be "my own Tor service": SOCKS5 to `127.0.0.1:9050`, port editable, for users who run Tor already or need its bridges and pluggable transports. Onion addresses (`.onion`) work with both. We rejected bundling the C `tor` binary (a second process to ship, sign and update on two platforms) and requiring a separate Tor install (story 4 asks for one toggle).

## Consequences

- The binary grows by the size of arti. The release checklist tracks it.
- The first Tor connection takes as long as a bootstrap (often 5 to 30 seconds). Later ones reuse the running client until the app quits.
- To check before building on it, in arti-client 0.49: in-process tokio streams usable as `AsyncRead + AsyncWrite`, per-stream isolation tokens, bootstrap progress events, and setting the state and cache folders.
