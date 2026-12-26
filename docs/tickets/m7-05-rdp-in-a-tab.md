# M7-05 RDP in a Tab

**Status:** done (2026-12-25)

**Blocked by:** M7-04

- An RDP Pane draws the desktop on a canvas, scaled to fit or 1:1 with scroll bars; keyboard focus and a "Send Ctrl+Alt+Del" item; full screen for the Tab.
- It sits in the same Tabs and splits as terminals, shows the route and Burner labels, and takes part in workspace restore (reconnect, never automatic).
- Imports: MobaXterm RDP sessions become RDP Profiles.

## Acceptance
- Component tests for scaling and input mapping; hand checks against Windows 11 and Windows Server 2022, and `xrdp` on Linux.
- 60 seconds of moving a window stays under 2 frames of lag on the reference machine.
