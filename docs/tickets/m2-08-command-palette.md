# M2-08 Command palette

**Status:** done (2026-12-22)

**Blocked by:** M2-03

Ctrl+Shift+P (plain Ctrl+K is readline's kill-line and stays with the shell) opens one fuzzy list of Profiles and app actions (every entry of the shortcut table, plus New local shell, Lock Vault, switch theme, open Settings).
- Recent Profiles first; matched characters highlighted; each action shows its shortcut.
- Built on the shadcn `command` component (cmdk).

## Acceptance
- Opens in under 50 ms with 500 Profiles; fully keyboard-driven; Esc returns focus to the Pane it came from.
- The shortcut table in Settings and the palette read from the same list, so they cannot drift.
