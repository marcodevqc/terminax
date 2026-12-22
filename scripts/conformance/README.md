# Terminal conformance

Run these inside a Terminax Pane on every release (see `docs/release-checklist.md`).
Run each one twice: Settings, Terminal, Renderer set to WebGL, then to DOM.

| Fixture | Command | Pass when |
|---|---|---|
| Unicode widths | `cat scripts/conformance/unicode.txt` | Every row's final `\|` sits under the ruler's. |
| Colour and attributes | `sh scripts/conformance/colors.sh` | The gradient is smooth; every attribute is visible; the OSC 8 link opens on Ctrl+click only. |
| Shell-integration marks | `sh scripts/conformance/marks.sh` | 3 amber marks in the scrollbar; Ctrl+Shift+Up/Down jumps; Ctrl+Shift+O copies `output 3, line 1..3`. |
| Throughput | `sh scripts/conformance/flood.sh` | The window stays responsive; Ctrl+C stops output within 200 ms. |
| vttest | `vttest` (`pacman -S vttest`, `apt install vttest`) | Screens 1, 2, 3 and 8 match their on-screen descriptions. |

Automated equivalents in `cargo test -p terminax-core`: `backpressure_bounds_unacked_bytes`
(memory stays bounded under a slow UI) and `ctrl_c_stops_a_flood` (under 200 ms, Unix).

## SSH interop

```sh
scripts/conformance/ssh-interop.sh
```

Starts two OpenSSH servers in containers (`scripts/conformance/ssh/`, bound to 127.0.0.1:2231
and :2232), runs `crates/terminax-core/tests/interop.rs` against them, then removes them. Needs
Docker with Compose and `ssh-agent`. It covers password, each key type, an encrypted key with a
wrong then right passphrase, a real `ssh-agent`, keyboard-interactive (PAM: password, then a
TOTP code), a Jump Host, a changed host key, and Ctrl+C during a 100 MB `cat`. CI runs it on
every PR (`ssh-interop` job). Extra arguments go to the test binary, e.g. `ssh-interop.sh jump_host`.
Without the script, `cargo test` skips these tests.
