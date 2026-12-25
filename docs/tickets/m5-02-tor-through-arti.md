# M5-02 Tor through arti

**Status:** done (2026-12-25)

**Blocked by:** M5-01

Per ADR 0014.
- New crate `crates/terminax-tor` wrapping `arti-client`: one `TorClient` per app, created unbootstrapped and bootstrapped on the first `connect`. Its state and cache live in the app data folder under `tor/`.
- `connect(host, port, isolation)` returns a stream for `net::dial`. Each Profile id maps to its own isolation token.
- Bootstrap progress (percent and phase) is reported to the Session that waits for it. A bootstrap that fails or takes more than 120 s fails that Session with arti's reason in plain words, and the next attempt starts over.
- "My own Tor service" is a SOCKS5 route preset (`127.0.0.1:9050`), with no arti involved.
- `.onion` hosts are allowed on Tor routes and refused (with a reason) on direct ones.
- `cargo deny` stays green: check arti's license tree and add only what it needs.

## Acceptance
- Before building on it, check the arti-client facts ADR 0014 lists (tokio streams, isolation tokens, progress events, folder settings) and record them in the ADR.
- Unit tests for the isolation mapping, and that nothing starts Tor before a Tor route is used (no `tor/` folder is created at app start).
- Nightly CI (not per push, since it uses the live network): bootstrap and fetch an SSH banner over Tor from a public host, and from an onion service.
