# M6-09 Custom key bindings

**Status:** done (2026-12-25)

**Blocked by:** none

- A Settings page lists every shortcut; each can be rebound by pressing the new keys, or cleared. Conflicts are shown and must be resolved before saving.
- A binding can also send text or run a Snippet.
- Bindings that would take keys a shell needs (Ctrl+C, Ctrl+D, Ctrl+Z, plain letters) warn first.

## Acceptance
- Tests for conflict detection and for the shell-key warning.
- Every rebinding is used by the palette and the menus' hints.
