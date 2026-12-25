# M3-03 The File Panel follows `cd`

**Status:** done (2026-12-24)

**Blocked by:** M3-02

Per ADR 0009.
- An SSH Pane's OSC 7 updates the Pane's remote folder; the File Panel follows it while "Follow" is on (the default). Browsing elsewhere in the panel turns Follow off until the user turns it back on or presses the path's "jump to shell folder" button.
- When no OSC 7 has arrived after the first prompt, the File Panel says so and offers "Follow this shell": it shows the exact line it will type (a bash and a zsh variant; the user picks, bash by default) and types it only on confirm.
- A Profile option "Set up folder following after login" sends the same line after each login.
- The path from OSC 7 is only a hint: it is opened through SFTP like any typed path.

## Acceptance
- Against the OpenSSH container: with the hook, `cd /tmp` moves the File Panel to `/tmp` within 300 ms of the prompt; without it, the offer appears and nothing is typed until confirmed.
- The typed line stays out of shell history (bash and zsh with default settings).
- A hostile OSC 7 (`file://x/../../etc`, a huge payload, control characters) never moves the panel outside what SFTP itself resolves, and never crashes it.
