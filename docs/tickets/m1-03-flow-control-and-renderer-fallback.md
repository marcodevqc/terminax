# M1-03 Flow control and renderer fallback

**Status:** done (2026-12-22)

**Blocked by:** M1-02

**Flow control:** the UI acknowledges bytes through xterm's `write(data, callback)`. Rust pauses reading the PTY while the unacknowledged total is over a high-water mark (start at 512 KB with a 128 KB low-water mark; tune with measurements). The flow-control state machine gets a unit test in `terminax-core`.

**Renderer fallback (ADR 0005):** if WebGL context creation fails, the context is lost, or frame time stays bad during a startup probe, dispose the WebGL addon and use the DOM renderer. Settings gets a "Renderer: Auto / WebGL / DOM" option.

**Measurement:** a dev-only overlay that shows renderer, FPS, and keypress-to-paint latency.

## Acceptance
- `cat` of a 100 MB file: the UI stays interactive, and Ctrl+C stops output within 200 ms.
- Linux X11, Linux Wayland and Windows 11 numbers are recorded in `docs/perf.md`.
- Forcing the WebGL context to be lost recovers to the DOM renderer without losing the buffer.
