# M5-08 Workspace restore

**Status:** done (2026-12-25)

**Blocked by:** M5-07 (Burner Panes are left out)

Per ADR 0016.
- `Store.workspace`: Tabs, split layout and sizes, each Pane's Profile id (or local shell with its last folder), whether its File Panel was open and on which folder, and the active Tab and Pane. Serde default, so older Vaults open with none.
- Saved about a second after the layout changes and on quit. Never scrollback, never Burner Panes.
- After unlock: local shells start in their folders. Remote Panes show their Profile and "Reconnect" (Enter), and a Tab with several offers "Reconnect all". A missing Profile shows "This Profile no longer exists" with Close.
- Settings: "Restore my workspace on restart", on by default. Turning it off clears what was saved.

## Acceptance
- Unit tests for saving and restoring layouts (nested splits, zoomed Pane, File Panel state), a missing Profile, and Burner Panes left out.
- The pre-M5 Vault fixture opens with no workspace. A Vault saved with one reopens with the same layout.
- Checked in the app: quit with three Tabs (local, SSH with File Panel, split), restart, unlock, and the same layout comes back.
