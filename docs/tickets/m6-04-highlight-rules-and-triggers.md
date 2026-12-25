# M6-04 Highlight rules and triggers

**Status:** done (2026-12-25)

**Blocked by:** none

- A highlight rule is a pattern (plain text or a regular expression) with a colour and style; rules apply to output as it arrives, global or per Profile. A built-in set (errors, warnings, IP addresses, UUIDs) can be switched on.
- A trigger is a pattern with an action: notify (desktop notification, only when the window is not focused), bell, or send text. "Send text" is off for Burner Sessions and asks the first time it would fire on a Profile.
- Patterns run on the decoded text a line at a time, with a time limit per line, so a bad regex cannot freeze a Pane.
- Rules and triggers are kept in the Vault.

## Acceptance
- Unit tests for matching across chunk boundaries, the time limit, and a trigger firing once per match.
- 100 MB of `cat` with the built-in set on stays within the M1 throughput budget.
