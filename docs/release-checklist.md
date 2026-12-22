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

## SSH logins (Windows 11 by hand; Linux is covered by tests)
- [ ] SSH agent login through the Windows OpenSSH agent (`ssh-agent` service running, key added with `ssh-add`)
- [ ] SSH agent login through Pageant, with the OpenSSH agent service stopped
- [ ] A key referenced by its path (`C:\Users\<you>\.ssh\id_ed25519`) logs in; an encrypted one asks for its passphrase
- [ ] Keyboard-interactive with a one-time code against a real server (e.g. `pam_google_authenticator`)

## Gates
- [ ] CI green on Linux and Windows
- [ ] `cargo audit`, `pnpm audit --prod`, `cargo deny check`, `gitleaks detect` clean
