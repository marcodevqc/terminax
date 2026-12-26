# M4-05 Importers: PuTTY, ssh config and MobaXterm

**Status:** done (2026-12-24)

**Blocked by:** M4-01

Parsers in `terminax-core` that turn another tool's saved sessions into an import plan; nothing is saved until the user confirms (M4-06).
- **PuTTY**: a `.reg` export (UTF-16 or ANSI) of `HKCU\Software\SimonTatham\PuTTY\Sessions`, and on Windows the registry itself. Host, port, user, protocol (SSH, Telnet), key file (`.ppk`, converted to OpenSSH form when imported into the Vault, encrypted ones asked for their passphrase once), proxy settings noted for M5, session names URL-decoded into folders by `/` when present.
- **OpenSSH config**: `~/.ssh/config` with `Include` (relative to `~/.ssh`, globs, depth capped at 8), `Host` blocks with literal names only (patterns with `*`, `?` or `!` are skipped and listed), `HostName`, `Port`, `User`, `IdentityFile` (with `~` and `%d`, `%u`, `%h` expanded), `ProxyJump` (first hop becomes the Jump Host Profile; longer chains noted), `IdentitiesOnly`. Everything else is ignored and counted.
- **MobaXterm**: `.mxtsessions` exports and `MobaXterm.ini` `[Bookmarks*]` sections: SSH, Telnet and FTP/SFTP sessions with host, port, user, folder and key path; other kinds (RDP, VNC, serial...) are listed as skipped with the reason. Format is learned from exports, never from MobaXterm's code (ADR 0002).
- The plan: Profiles to create, keys to read, folders, and every skipped item with a reason. Duplicates of existing Profiles (same protocol, host, port and user) are marked, not created twice.
- Parsers are pure functions over bytes, bounded (file size capped at 4 MB, lines at 64 KiB), and never panic.

## Acceptance
- Fixtures: real exports (anonymised) from PuTTY 0.7x and 0.8x, MobaXterm 23+ and several `ssh_config` files with `Include`; the user supplies one real PuTTY and one real MobaXterm export before this ticket closes (the milestone's exit check).
- A fuzz target per parser runs for 10 minutes in CI's nightly job without a crash.
- Passwords are never read from imports: MobaXterm's stored passwords are encrypted with a machine secret and PuTTY stores none; the plan says so.
