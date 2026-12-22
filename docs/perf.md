# Performance record

Measured with the Ctrl+Shift+F12 readout (echo = keypress to painted echo, through the PTY)
and `scripts/conformance/flood.sh`. Add a row per system per release.

| Date | System | Renderer | Echo (ms) | 100 MB flood | Ctrl+C stop | Notes |
|---|---|---|---|---|---|---|
| 2026-12-22 | core tests, Linux | n/a | n/a | 32 MB, unacked stays ≤ 576 KB | < 200 ms | `cargo test -p terminax-core` |
| | Linux Wayland (KDE) | WebGL | not yet measured | | | |
| | Linux X11 | WebGL | not yet measured | | | |
| | Windows 11 | WebGL | not yet measured | | | |
