# M5-06 Broadcast Input

**Status:** done (2026-12-25)

**Blocked by:** none

- In a Tab, choose which Panes receive (a toggle on each Pane, "all Panes in this Tab", and a shortcut to turn it on and off). File Panels and ended Sessions are never chosen.
- While on, what is typed in the focused Pane (keys, IME text, paste) goes to every chosen Pane through each Pane's normal input path, so flow control and each protocol's encoding apply as usual.
- Every receiving Pane shows it clearly (an accent border and a "Broadcast" badge). The Tab shows a count, and the mode cannot be on unnoticed.
- A multi-line paste into more than one Pane asks first, showing how many Panes and lines.
- Resizing, scrolling, search and selection stay per Pane.

## Acceptance
- Unit tests for choosing, leaving and Panes closing mid-broadcast.
- Typing into four Panes (local and SSH) arrives in each in order, and IME composition arrives once per Pane.
- Visible and announced to screen readers when it turns on and off.
