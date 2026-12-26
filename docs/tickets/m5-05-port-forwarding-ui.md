# M5-05 Port forwarding in the UI

**Status:** done (2026-12-25)

**Blocked by:** M5-04

- Profile dialog: a Forwards list (kind, listen address and port, target), validated inline. A clear warning when a forward listens on all interfaces.
- On a live SSH Pane: a Forwards item in the status bar with the count, opening a popover that lists each forward with its state, connection count and reason when failed, a stop and start button, and "Add for this Session".
- Command palette: "Add port forward" for the active SSH Pane.
- Burner Sessions: forwards added live are never saved.

## Acceptance
- Keyboard-complete; screen readers hear each forward's state.
- Browser preview modes (listening, failed, many forwards); checked with chrome-devtools at both widths.
