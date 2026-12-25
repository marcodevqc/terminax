# M1-08 Terminal polish and shell integration

**Status:** done (2026-12-22)

**Blocked by:** M1-02

- Addons: `@xterm/addon-web-links` (opens links only after Ctrl+click, http/https only), `@xterm/addon-search` (find bar), `@xterm/addon-image` (Sixel and iTerm2 images, with a size cap), and `@xterm/addon-ligatures` (check it works under Tauri; otherwise turn ligatures off and document why).
- Shell integration: parse OSC 7 (current folder) and OSC 133 (prompt and command marks). Show prompt marks in the scrollbar gutter, jump to the previous or next command, and add a "copy last command output" action. Ship opt-in integration snippets for bash, zsh, fish and PowerShell.
- Clipboard: no OSC 52 writes by default (prompt for each host), and a warning when pasting multiple lines.
- Copy and paste: Ctrl+Shift+C / Ctrl+Shift+V, plus middle-click paste on Linux.

## Acceptance
- A fixture script that emits OSC 7 and 133 drives the gutter marks in a UI test.
- A malicious-link fixture (`javascript:`, `file:`) never opens.
