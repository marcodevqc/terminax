# M7-02 Serial in the workspace

**Status:** done (2026-12-25); still open: component tests for the settings form (model and validation tests only)

**Blocked by:** M7-01

- The Profile dialog gains Serial, with the port list refreshed when the dialog opens and a "Refresh" button; common baud rates in a list, any value typed.
- The status bar shows port and settings (`/dev/ttyUSB0 115200 8N1`), and the Pane menu offers Send Break and the line-ending choice.
- MobaXterm and PuTTY serial sessions import as Serial Profiles.
- Session logs (M6-06), Snippets and macros work on serial Panes.

## Acceptance
- Component tests for the settings form; import tests from PuTTY and MobaXterm fixtures.
- Hand check on Windows 11 with a USB serial adapter.
