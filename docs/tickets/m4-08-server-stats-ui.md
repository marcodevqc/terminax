# M4-08 Server Stats in the UI

**Status:** done (2026-12-24)

**Blocked by:** M4-07

A thin strip along the bottom of every SSH Pane, in the spirit of MobaXterm's remote monitoring bar but in Terminax's look.
- Always visible in a connected SSH Pane (when Server Stats are on): CPU % with a tiny 60-second sparkline, memory used of total, load (1 min), network down and up rates with sparklines, and the fullest disk as used of size. Numbers in tabular figures; units scale (KB/s to GB/s, MB to TB).
- Colour only when it matters: CPU, memory or a disk over 90% turns the value to the warning colour, never colour alone (an icon or label too).
- Click (or Enter) opens a popover with details: per-core bars, every interface with its rates, every filesystem with a bar, swap, uptime, and the time of the last sample.
- `NotLinux`, stalled and ended states say so in the strip in a muted line, and the strip can be closed for that Pane.
- Settings: "Show Server Stats for SSH Panes" (on by default) and a per-Profile override ("Default", "On", "Off") in the Profile dialog, with a one-line note that it runs a read-only command on the server.
- Sampling pauses when the Pane's Tab is not visible or the window is minimised, and resumes when shown.
- Screen readers: the strip is a labelled group, values are read on focus, not announced on every sample; the popover is a dialog with a heading.

## Acceptance
- Screenshots at narrow (the strip drops sparklines, then the disk, before anything overlaps) and wide Pane sizes, light and dark themes, worst-case numbers (128 cores, 2 TB of RAM, 40 Gbit/s); console clean.
- 16 SSH Panes with Server Stats on keep the UI at 60 fps (performance trace).
