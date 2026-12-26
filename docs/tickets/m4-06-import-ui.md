# M4-06 Import in the UI

**Status:** done (2026-12-24)

**Blocked by:** M4-05

- "Import…" in the Profiles sidebar menu and the command palette: choose PuTTY (on Windows, "From this computer's registry" or a `.reg` file), OpenSSH config (defaults to `~/.ssh/config`) or MobaXterm (a `.mxtsessions` or `MobaXterm.ini` file), with the native file dialog.
- A preview lists what will be created, grouped by folder, each with a checkbox (all on), duplicates unchecked and labelled, and skipped items in a collapsed section with their reasons. Keys referenced are listed with whether the file was found.
- Import writes everything in one Vault edit (all or nothing); keys are read into the Vault, never linked by path unless the user picks "Keep using the file".
- A summary afterwards: created, skipped, keys imported, with a link to each new folder.

## Acceptance
- Fully keyboard-reachable; screenshots of the preview with 200 sessions and with every kind of skip; console clean.
- Cancelling at any step leaves the Vault unchanged (test).
