# Release checklist

Copy this into the release issue and tick each line on each system.
Systems: Windows 11, Linux Wayland, Linux X11. Renderers: WebGL and DOM.

## Apps render correctly (borders, colours, mouse, resize)
- [ ] vim
- [ ] tmux (split, resize the Pane while attached)
- [ ] htop
- [ ] btop
- [ ] mc
- [ ] fzf

## Fixtures (`scripts/conformance/README.md`)
- [ ] `unicode.txt` lines up
- [ ] `colors.sh`
- [ ] `marks.sh`
- [ ] `flood.sh`: responsive, Ctrl+C under 200 ms
- [ ] vttest screens 1, 2, 3, 8

## Feel
- [ ] Input lag under 10 ms (Ctrl+Shift+F12 shows the echo time; record it in `docs/perf.md`)
- [ ] Forcing WebGL context loss falls back to DOM without losing the buffer

## Gates
- [ ] CI green on Linux and Windows
- [ ] `cargo audit`, `pnpm audit --prod`, `cargo deny check`, `gitleaks detect` clean
