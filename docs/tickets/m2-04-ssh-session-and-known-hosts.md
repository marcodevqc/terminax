# M2-04 SSH Session with password login, and Known Hosts

**Status:** done (2026-12-22)

**Blocked by:** M2-03

The first SSH vertical slice (ADR 0006).
- `SshSession` implements `TerminalSession`: connect (with a timeout), authenticate, request a PTY (`xterm-256color`, the Pane's size), start a shell, stream bytes both ways through the same flow control as the local shell, resize, report the exit status, and close.
- Password login, typed at connect time or saved in the Vault (opt-in checkbox).
- Known Hosts: on first contact, a dialog shows the key type and SHA-256 fingerprint and offers Trust or Cancel. A changed key is a hard block with a full-pane explanation and no "connect anyway". Known Hosts live in the Vault.
- Connection states in the Pane: connecting, authenticating, failed (with the reason and Retry), disconnected (with Reconnect).
- A test fixture: an in-process `russh` server for unit tests.

## Acceptance
- Against the in-process server: password login, wrong password, unknown host, changed host key, PTY resize and remote exit code are all tested.
- Against a real OpenSSH server (see M2-07): vim, htop and tmux render as they do locally.
- The host key is checked before any credential is sent.
- No password or key material appears in logs or error messages (checked by a test that greps the captured output).
