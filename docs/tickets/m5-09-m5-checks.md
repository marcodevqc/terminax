# M5-09 Interop CI, docs and the M5 exit check

**Status:** done (2026-12-25)

**Blocked by:** M5-03, M5-05, M5-06, M5-07, M5-08

- A SOCKS5 proxy container (with and without a password) beside the OpenSSH, FTP and Telnet ones. SSH, SFTP, FTP (data connections included) and Telnet are run through it in CI.
- The nightly Tor job from M5-02, which reports and does not block.
- `scripts/conformance/README.md` and `docs/release-checklist.md` gain Proxy Routes, Tor, port forwarding, Broadcast Input, Burner and restore sections, including the hand checks on Windows 11.
- Spec and glossary updated if anything changed while building.

## Acceptance
- Exit check: a Tor Profile connects (built-in arti, and own Tor service), and `burner-diff.sh` finds no new or changed file after a Burner Session, on Linux and Windows 11.
- The interop job stays green and under 12 minutes.
