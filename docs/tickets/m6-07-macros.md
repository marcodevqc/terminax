# M6-07 Macro recording and replay

**Status:** done (2026-12-25); still open: replay against the SSH interop server is a release hand check, not automated

**Blocked by:** M6-01

- Record what is typed into a Pane (keys only, never output) until stopped; save it as a Snippet-like macro with optional "wait for text" steps between lines, added while recording or afterwards.
- Replay types the steps into the target Pane, waiting for each expected text (with a timeout) before the next.
- Password prompts are not recorded: typing while the terminal does not echo is replaced by a `{{password}}` variable asked for at replay.

## Acceptance
- Tests for recording, the no-echo replacement, waits and their timeout.
- A recorded login-and-command macro replays against the SSH interop server.
