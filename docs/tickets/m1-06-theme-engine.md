# M1-06 Theme engine and importers

**Status:** done (2026-12-22)

**Blocked by:** M1-04

- A theme format: the 16 ANSI colors, foreground, background, cursor and selection, plus optional window color overrides.
- Window colors are derived from the terminal palette, with contrast-safe adjustments (in OKLCH) so text always meets AA.
- About 12 hand-tuned built-in themes, dark and light. Each is checked against vim, htop and `ls --color` output.
- Importers for iTerm2 `.itermcolors` (plist), Windows Terminal scheme JSON, and base16 YAML. Parsing happens in Rust; bad files produce a clear error and never a partial theme.
- Switching themes live repaints every Pane without flicker.

## Acceptance
- Parser unit tests, with one real file per format plus malformed cases.
- A gallery view shows all themes on the same sample output.
