# M4-01 Profiles for every protocol

**Status:** done (2026-12-24)

**Blocked by:** none

Profiles today are SSH only. Give them a protocol, so Telnet, FTP and FTPS have somewhere to live.
- `Profile.protocol`: `ssh` (default, so every saved Profile still opens), `telnet`, `ftp`, `ftps-explicit`, `ftps-implicit`. Default ports 22, 23, 21, 21 and 990, filled in when the protocol changes and the port was still the old default.
- Only the fields a protocol uses are kept and shown: Jump Host, keys, agent and keyboard-interactive and the folder-following option are SSH only; FTP and FTPS use password or anonymous; Telnet has no login fields (the server asks in the terminal).
- `validate()` refuses combinations that cannot work (a Jump Host on an FTP Profile, a key login on Telnet), with a message per field, shown inline in the Profile dialog as today.
- Known Hosts gain a kind: an SSH host key or a TLS certificate (ADR 0010), so an FTPS certificate and an SSH key on the same address never collide.
- The sidebar and the command palette show the protocol for non-SSH Profiles (a small label, not a new icon set).

## Acceptance
- A Vault saved before this change opens unchanged, every Profile as SSH (test with a stored fixture).
- Unit tests for each protocol's defaults and refused combinations.
- The Profile dialog is keyboard-complete; Protocol is its first field, so Host and Port keep their place when it changes, and only the fields the protocol uses are shown.
