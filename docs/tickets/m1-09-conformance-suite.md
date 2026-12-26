# M1-09 Terminal conformance suite and M1 sign-off

**Status:** done (2026-12-22)

**Blocked by:** M1-03, M1-05, M1-07, M1-08

Turn the spec's release checks into something we can run again and again:
- `scripts/conformance/`: a Unicode fixture (ZWJ emoji, CJK, combining marks, box drawing), 24-bit color and attribute fixtures, and a guide for running the `vttest` screens.
- Screenshot tests: run each fixture in a Pane and compare against reference images (WebGL and DOM, per system), with a tolerance.
- A manual checklist in `docs/release-checklist.md` for vim, tmux, htop, btop, mc and fzf on Windows 11, Wayland and X11.

## Acceptance
- Every M1 release check in the spec passes and is recorded in `docs/perf.md` and the checklist.
- If the Linux input-lag target is missed, open the follow-up ADR (revisit a Rust renderer) before M2 starts.
