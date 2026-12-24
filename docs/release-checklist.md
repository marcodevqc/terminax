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

## Files and transfers (Linux and Windows 11)
- [ ] `scripts/conformance/transfer-10g.sh` passes: 10 GB each way with two forced disconnects, SHA-256 equal, both directions at least 80% of OpenSSH `sftp` (paste its last lines into the release issue)
- [ ] Drag a folder from the desktop onto the File Panel; it uploads into the folder shown
- [ ] Close the app with a Transfer running: it asks first; reopening offers to resume it

## FTP and FTPS (Windows 11 by hand; Linux is covered by tests)
- [ ] Plain FTP warns before connecting and once more only after the Profile changes
- [ ] Explicit and implicit FTPS against a server with a self-signed certificate: unknown, trusted, then changed (refused)
- [ ] Upload and download a 1 GB file; pause and resume each way
- [ ] A Windows FTP server (IIS FTP or FileZilla Server) lists its folders, DOS-style `LIST` included

## Telnet (Windows 11 by hand; Linux is covered by tests)
- [ ] A Telnet Profile warns that it is not encrypted, logs in, and `vim` resizes with the Pane
- [ ] A network device's Telnet console (or `telnetd` in WSL) works with arrow keys and Ctrl+C

## Server Stats (Linux and Windows 11)
- [ ] An SSH Pane to a Linux server shows CPU, memory, load, network and disk; the details open with Enter
- [ ] A Windows or BSD server shows "Server Stats need a Linux server."
- [ ] Switching Tabs or minimising the window stops the samples (the server's process list shows no `sh` loop) and they resume when shown
- [ ] Turning it off in Settings, or for one Profile, removes the strip

## Import (Windows 11 and Linux)
- [ ] PuTTY from the registry (Windows) and from a `.reg` export: every SSH and Telnet session appears, folders kept, keys offered
- [ ] A MobaXterm `.mxtsessions` export: SSH, Telnet and FTP sessions, folders and SSH keys come across; check key and gateway fields against MobaXterm
- [ ] `~/.ssh/config` with `Include` and `ProxyJump`: hosts and Jump Hosts come across, `Match` blocks are listed as ignored
- [ ] The imported Profiles connect

## Gates
- [ ] CI green on Linux and Windows
- [ ] `cargo audit`, `pnpm audit --prod`, `cargo deny check`, `gitleaks detect` clean
