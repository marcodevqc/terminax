# M6-06 Session logs (opt-in)

**Status:** done (2026-12-25)

**Blocked by:** none

- Per Profile, and for one open Pane from its menu: "Log this Session" with a folder, plain or raw, and optional timestamps (ADR 0018).
- Plain logs strip escape codes and keep the text as it would read on screen; raw keeps the bytes for replay.
- The status bar shows "Logging to name" while on; turning it off closes the file.
- A Burner Session is never logged.

## Acceptance
- Tests for the escape-code stripper, timestamps at line starts, and a Burner Session from a logging Profile writing nothing.
- `burner-diff.sh` stays clean with logging on in the Profile.
