# M6-01 Snippets core

**Status:** done (2026-12-25)

**Blocked by:** none

- A Snippet has a name, a body (one or more lines), optional tags, and a scope: global, or a list of Profiles. Snippets live in the Vault (their text can name hosts and paths).
- Variables in the body: `{{name}}` asks for a value when run, `{{name:default}}` pre-fills it; `{{profile.host}}`, `{{profile.user}}` and `{{cwd}}` fill from the Pane. A literal `{{` is written `{{{{`.
- Running a Snippet types its body into the target Pane through the normal input path (paste guard, flow control). A trailing newline is only sent if the Snippet says "run" (otherwise it is left on the prompt to check).
- Up to 1,000 Snippets; a body is at most 64 KiB.

## Acceptance
- Unit tests for the variable parser (defaults, escapes, unknown names, malformed braces) and for the Vault round trip, including a Vault from M5 with no Snippets.
- A Snippet never reads a secret: no variable reaches passwords or keys.
