# M2-03 Profiles and the sidebar

**Status:** done (2026-12-22)

**Blocked by:** M2-02

- A Profile holds: name, host, port, user, login method (password, key, agent, keyboard-interactive), optional Jump Host, folder, tags, and an optional colour. Stored in the Vault.
- A collapsible sidebar (Ctrl+Shift+B; plain Ctrl+B is the tmux prefix and stays with the shell) left of the Tabs: folders, tags, a filter box, and "Local shell" pinned on top. Drag Profiles between folders.
- Create, edit, duplicate and delete in a dialog with inline validation (host required, port 1–65535).
- Opening a Profile (Enter, double-click) starts a Session in a new Tab; with Ctrl, in a split of the current Tab. The Tab shows the Profile's name and colour.
- Locked Vault: the sidebar shows the unlock prompt in place of the list.

## Acceptance
- 500 Profiles in 40 folders filter instantly (under 16 ms per keystroke).
- Every action works from the keyboard; the tree follows the ARIA tree pattern.
- Unit tests for the Profile model's validation and for moving between folders.
