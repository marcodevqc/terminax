# M1-07 Settings

**Status:** done (2026-12-22)

**Blocked by:** M1-05, M1-06

`config.toml` in the OS config folder, loaded and validated in `terminax-core` with defaults applied. An unknown or invalid key is reported in the UI; the file is never silently rewritten. Writes are atomic.

The Settings view, with live preview:
- **Appearance:** theme, accent, UI density.
- **Terminal:** font family, size, line height, ligatures on or off, cursor style and blink, scrollback lines, bell (none / visual / sound), copy on select, right-click behavior, renderer.
- **Shell:** default shell and its arguments.
- **Keybindings:** a view of the shortcuts (editing comes later).

## Acceptance
- Round-trip test: load, edit, save, reload gives an identical config.
- A corrupt file falls back to defaults with a visible warning, and the bad file is kept as `config.toml.bak`.
