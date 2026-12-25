# M6-03 Compose pane

**Status:** done (2026-12-25)

**Blocked by:** none

- A compose pane (toggle with a shortcut and from the palette) docks under the active Tab: a multi-line editor whose text is sent on Ctrl+Enter, to the active Pane or to the Broadcast Panes (a visible choice).
- Sending goes through the paste guard rules: control characters are shown, and more than one line into more than one Pane asks first.
- It keeps a short history of what was sent this run (in memory only, never saved; never for a Burner Pane).

## Acceptance
- Tests for the send target choice and for history staying in memory.
- Keyboard-complete; the target is announced when it changes.
