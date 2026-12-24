# Session logs are opt-in, per Profile, and never for Burner Sessions

ADR 0004 says Terminax writes no logs. Paid clients all offer a session log (what a terminal showed, saved to a file), and admins need one for change records. Terminax keeps its own posture: it still writes no log of its own, and a session log exists only when the user turns it on for a Profile (or for one open Pane). The user picks the folder; the file name holds the Profile name and the start time, and it is plain text with the escape codes taken out (a raw option keeps them, for replay). Each line can carry a timestamp. A Burner Session is never logged, whatever its Profile says, and turning logging on shows in the Pane's status bar for as long as it runs. Logs are not encrypted: they are files the user asked for, like a download, and the setting says so. We rejected logging into the Vault (it would grow without bound and could not be read by other tools) and a global "log everything" switch (one forgotten switch would quietly record every password typed at a prompt that echoes).

## Consequences

- ADR 0004's "no logs" now reads "no logs the user did not ask for".
- `burner-diff.sh` must still find nothing after a Burner Session from a Profile with logging on.
