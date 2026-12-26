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

## Proxy Routes and Tor (Linux and Windows 11)
- [ ] A Profile through a SOCKS5 proxy with a password connects; the password is asked for once and can be saved in the Vault
- [ ] A proxy that refuses shows "This Session goes through …" and the proxy's reason
- [ ] A Tor Profile connects with Tor built in: the progress bar moves through its phases, then the shell opens
- [ ] A Tor Profile connects through your own Tor service (127.0.0.1:9050)
- [ ] An `.onion` host connects only over Tor; the Profile dialog says so
- [ ] "Open through Tor" from the sidebar and the palette routes that one Session only

## Port forwarding (Linux and Windows 11)
- [ ] A Profile's `-L`, `-R` and `-D` forwards start after login; the status bar counts them
- [ ] A local port already in use shows as failed with its reason, and the Session still opens
- [ ] Stop, Start, Remove and "Add for this Session" work from the status bar popover
- [ ] "Listen on all interfaces" warns before it is saved

## Broadcast Input (Linux and Windows 11)
- [ ] Ctrl+Shift+A marks every Pane in the Tab; typing goes to all of them; the badge and status bar say how many
- [ ] Clicking a Pane's Broadcast badge leaves it out
- [ ] A multi-line paste asks once, naming how many Panes receive it
- [ ] Mouse clicks and scrolling in vim or htop (mouse on) reach only the Pane under the pointer

## Burner Sessions (Linux and Windows 11)
- [ ] `scripts/conformance/burner-diff.sh` around a Burner SSH Session with SFTP prints `Nothing new or changed.`
- [ ] The Burner trust prompt never offers to save; the Tab, Pane and status bar say Burner
- [ ] A Burner quick connect needs the Vault unlocked and never uses a saved password
- [ ] A Burner Session is not in history, its Transfers are not offered for resume, and it is not restored

## Workspace restore (Linux and Windows 11)
- [ ] Quit with split Tabs, an SSH Pane and a File Panel open; after unlock the layout returns, local shells in their folders, the SSH Pane waiting on Reconnect
- [ ] "Reconnect all" in a Tab with several remote Panes; a deleted Profile's Pane says so and offers Close
- [ ] Turning "Restore my workspace on restart" off clears the saved layout

## Snippets and compose pane (Linux and Windows 11)
- [ ] A Snippet with `{{host:default}}` asks once, pre-filled; `{{profile.host}}` fills itself; a pinned one shows on the button bar
- [ ] "New Snippet from selection" in the terminal menu opens the editor with the selected text
- [ ] Ctrl+Shift+K opens the compose pane; Ctrl+Enter sends to this Pane or to every Broadcast Pane; Ctrl+↑/↓ steps through history
- [ ] Compose history is not kept when any receiving Pane is a Burner one

## Highlight rules and triggers (Linux and Windows 11)
- [ ] The built-in set colours `error`, `warning` and IPs in `journalctl` output, in WebGL and DOM renderers
- [ ] A pattern that takes too long is switched off and marked slow; the Pane stays responsive
- [ ] With the built-in set on, `scripts/conformance/flood.sh` (100 MB of `cat`) keeps the Pane answering keys throughout, as M1's flood check asks; record its time with highlights on and off in docs/perf.md
- [ ] A Notify trigger shows a desktop notification (none with the line for a Burner Pane); a Send trigger asks once per Profile before typing

## Remote editing (Linux and Windows 11)
- [ ] "Edit in your editor" opens a file in the system editor and in a configured one (e.g. `code --wait`); each save uploads and the strip says "saved"
- [ ] A change made on the server meanwhile asks Overwrite or Keep the server's
- [ ] Closing the File Panel, the Session or the app deletes the local copy (check `%LOCALAPPDATA%` on Windows)

## Session logs (Linux and Windows 11)
- [ ] A Profile with a plain, timed log writes `name-<start>.log` with escape codes out; raw keeps them; the status bar says "Logging to"
- [ ] "Log this Session…" and "Stop logging" from the Pane menu; the file is 0600 on Linux
- [ ] `burner-diff.sh` stays clean for a Burner Session from a Profile with logging on

## Macros (Linux and Windows 11)
- [ ] Record a login and a command; the password typed at the prompt is saved as `{{password}}`; "Wait for this" adds a wait
- [ ] Replay asks for the password (masked), waits for each text and stops with a reason after 15 s

## Shared logins and bulk edit (Linux and Windows 11)
- [ ] A Login used by two Profiles: changing its user changes both and forgets their saved passwords
- [ ] Deleting a Login in use asks; the Profiles keep its fields
- [ ] Ctrl+click three Profiles, "Edit…", change the folder: only the folder changes
- [ ] Import with "Share one Login" groups Profiles with the same user

## Key bindings (Linux and Windows 11)
- [ ] Rebind "New tab", save: the new keys work, the old ones do not, the palette shows the new keys
- [ ] Binding Ctrl+C warns; a chord used twice blocks saving until settled
- [ ] A Snippet put on keys types its text from any Pane

## Burner exit check, M6
- [ ] `burner-diff.sh` clean after a Burner Session that ran a Snippet, used the compose pane and edited a remote file

## Serial consoles (Windows 11 and Linux with a USB serial adapter)
- [ ] A COM port (Windows) or `/dev/ttyUSB0` (Linux) is listed; a device's console answers at its baud rate, Enter sending what the Profile says
- [ ] Break reaches the device (a Cisco or a router's boot loader stops); unplugging the adapter ends the Session with a message, not a hang

## X11 forwarding (Linux Wayland and X11; Windows 11 with VcXsrv)
- [ ] Untrusted: `xeyes` opens on this screen; `xinput test` of another window is refused
- [ ] Trusted: the warning shows in the Profile dialog; `xclock` opens; closing the Tab closes the windows
- [ ] With no display (Linux, `DISPLAY` unset) the Session still opens and says "X11 is not forwarded"; on Windows with no X server running, `xeyes` fails and the Session stays up

## RDP (Windows 11 against Windows Server 2022 and Windows 11 Pro; Linux against xrdp 0.10)
- [ ] First connection shows the certificate's fingerprint; trusting it connects, a changed certificate is refused full-screen
- [ ] NLA on: a wrong password asks again; with NLA off (xrdp) the desktop appears without its own login screen
- [ ] Typing, AltGr characters (é, @ on a French layout), arrows, the Windows key and Ctrl+Alt+Del reach the desktop; leaving the Pane mid-key leaves no key held
- [ ] Resizing the Pane resizes the desktop; Fit and 1:1 both map the pointer to where it is drawn
- [ ] 60 seconds of dragging a window around on the reference machine stays under 2 frames behind the pointer (HUD, Ctrl+Shift+F12)
- [ ] Clipboard on: text copies both ways; off, and in a Burner Session, nothing crosses
- [ ] Through a Jump Host and through Tor the desktop draws; the status bar names the route

## VNC (Linux against TigerVNC and x11vnc, a Raspberry Pi's VNC server, macOS Screen Sharing; Windows 11 against TightVNC Server)
- [ ] The plaintext warning shows unless the Profile says not to; through a Jump Host the status bar says inside SSH up to the Jump Host
- [ ] A wrong password asks again; the right one is offered for saving (never in a Burner Session)
- [ ] Keys, the wheel and the right button work; View only sends nothing; full screen leaves with Esc
- [ ] A server resize (`xrandr -s` under TigerVNC) redraws at the new size
- [ ] macOS Screen Sharing with "VNC viewers may control screen with password" on, and the Pi with RealVNC's authentication set to "VNC password", connect; with their default logins Terminax names the security types offered and refuses

## Burner exit check, M7
- [ ] `burner-diff.sh` clean after a Burner RDP Session with the clipboard used

## Gates
- [ ] CI green on Linux and Windows
- [ ] `cargo audit`, `pnpm audit --prod`, `cargo deny check`, `gitleaks detect` clean
