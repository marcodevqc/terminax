# M5-07 Burner Sessions

**Status:** done (2026-12-25)

**Blocked by:** none

Per ADR 0015.
- "Open as Burner" for any Profile (context menu, palette), and a Burner quick connect in the palette (`user@host:port` and a protocol, nothing saved).
- A `burner` flag on the Session, checked at every write. Known Hosts are trusted in memory only, the Session is not added to history, its unfinished Transfers are not kept, it is left out of workspace restore, and nothing about it reaches `config.toml` or the Vault.
- Saved passwords and keys may be used. Any "save this password" choice is hidden, and a changed host key is still a hard block.
- The Pane, its Tab and the status bar show "Burner" while it is open. Where Burner is chosen, one line says what it does not cover (downloads you choose, the server's logs, the OS's swap).
- A check that the UI never uses `localStorage`, `sessionStorage` or IndexedDB.

## Acceptance
- Tests for each write path that a Burner Session leaves it unchanged: Known Hosts, history, kept Transfers, workspace restore, and the Vault file's bytes.
- `scripts/conformance/burner-diff.sh`: snapshot of the app's config, data and cache folders and the home folder (`find -newer` plus hashes), open and use a Burner SSH Session with SFTP, close it, then diff. Nothing new or changed.
