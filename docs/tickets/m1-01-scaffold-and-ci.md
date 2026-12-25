# M1-01 Scaffold the workspace and CI

**Status:** done (2026-12-22)

**Blocked by:** none

Set up the repo layout from the spec: a Cargo workspace (`crates/terminax-core`, `src-tauri`), a Tauri v2 app, and `ui/` with Vite, React, TypeScript, Tailwind v4 and shadcn/ui (`components.json`). Add the GPLv3 `LICENSE`. Add `cargo-deny` with a license allowlist (MIT, Apache-2.0, BSD, MPL-2.0, ISC, Zlib, Unicode).

CI on GitHub Actions, on `ubuntu-latest` and `windows-latest`: `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test`, `cargo deny check`, `pnpm lint`, `pnpm typecheck`, `pnpm test`, `tauri build --debug`.

## Acceptance
- `pnpm tauri dev` opens an empty window on Linux and Windows.
- CI passes on both systems.
- Any dependency with a GPL-incompatible license fails `cargo deny`.
