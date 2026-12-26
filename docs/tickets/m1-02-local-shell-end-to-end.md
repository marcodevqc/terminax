# M1-02 Local shell end to end in one Pane

**Status:** done (2026-12-22)

**Blocked by:** M1-01

The first real vertical slice. In `terminax-core`:
- define the terminal **Session** trait (open, output byte stream, write, resize, close, status);
- implement it for the local shell with `portable-pty`: the user's login shell on Linux, PowerShell 7 if present on Windows, otherwise Windows PowerShell or cmd.

In `src-tauri`, add `session_open`, `session_write`, `session_resize` and `session_close` commands, with output on a `Channel<Vec<u8>>`.

In `ui/`, one full-window xterm.js Pane with `@xterm/addon-webgl`, `@xterm/addon-fit` and `@xterm/addon-unicode-graphemes`.

## Acceptance
- Typing, colors, resizing and Ctrl+C all work.
- vim, htop and tmux render correctly.
- Bytes travel as bytes end to end, with no UTF-8 decoding in Rust: split multibyte characters render correctly.
- A Rust integration test spawns a PTY, writes `echo hi`, and reads `hi` back (on both systems).
- Closing the Pane kills the child process tree, leaving no orphans.
