# M1-05 Tabs and split Panes

**Status:** done (2026-12-22)

**Blocked by:** M1-02, M1-04

- Tabs: new, close, reorder by drag, rename, and an activity dot for output in background Tabs.
- Panes: split right or down, drag dividers to resize, focus with the keyboard or mouse, close (the last Pane closes its Tab), maximize or restore one Pane.
- Default shortcuts: Ctrl+Shift+T for a new Tab, Ctrl+Shift+D / Ctrl+Shift+E to split, Alt+arrow keys to move focus, Ctrl+Shift+W to close. They must not clash with the shell; Ctrl+C and Ctrl+D always reach the PTY.
- The layout is a tree, held in a small store (zustand) and tested.

## Acceptance
- Unit tests for the layout tree: split, close, collapse and resize.
- 8 Panes running `htop` stay smooth.
- Resizing a divider sends exactly one PTY resize when the drag ends, plus throttled updates during the drag.
