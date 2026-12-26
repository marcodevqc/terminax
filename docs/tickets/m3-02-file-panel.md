# M3-02 File Panel

**Status:** done (2026-12-24)

**Blocked by:** M3-01

A File Panel docked beside an SSH Pane (Ctrl+Shift+J toggles it; also in the command palette and the shortcut table).
- Opens at the home folder; a breadcrumb path you can click or type into; Up and Refresh.
- Columns: name (with a file-type icon), size, modified, permissions; sort by any column; folders first.
- Virtualized list: 50,000 entries scroll at 60 fps.
- Fully keyboard-driven: arrows, Enter opens a folder, Backspace goes up, type-to-select, F2 renames, Delete removes (with a confirm that names what goes), Ctrl+Shift+N makes a folder.
- Context menu: rename, delete, new folder, permissions (an `rwx` grid plus the octal value), copy path.
- Hidden files are off by default with a toggle; the panel width is resizable and remembered.
- States: loading, empty folder, permission denied, connection lost (with Reconnect when the Pane reconnects).

## Acceptance
- Works on a Jump Host Profile exactly as on a direct one.
- Every action is reachable by keyboard and screen reader (list semantics, labelled buttons, visible focus).
- Deleting a folder asks once, says how many items it holds when known, and reports any file it could not remove.
- Screenshots at narrow and wide widths, console clean; checked with 50,000 entries.
