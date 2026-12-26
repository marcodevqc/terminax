# M3-05 Transfer Queue and drag and drop

**Status:** done (2026-12-24)

**Blocked by:** M3-02, M3-04

- Drag files or folders from the desktop onto the File Panel to upload into the folder shown (or onto a folder row). Download with the context menu or Ctrl+Shift+S: choose a local folder (native dialog), last one remembered.
- The Transfer Queue is a drawer above the status bar: each Transfer shows name, direction, Session, progress, rate and ETA, with pause, resume, retry and cancel; finished ones can be cleared. A folder Transfer expands to its files.
- The status bar shows a compact summary (count and overall progress) that opens the drawer.
- Conflict questions appear in the drawer, never as a modal that steals focus from the terminal.
- Failures say why in plain words ("Permission denied on /var/www/index.html") with Retry.

## Acceptance
- Fully keyboard-reachable; progress is announced politely to screen readers (not every tick).
- 1,000 queued Transfers keep the UI responsive (virtualized list, batched events).
- Closing the app with Transfers running asks first; reopening offers to resume the unfinished ones (their state is kept in the Vault, never in plain text on disk).
