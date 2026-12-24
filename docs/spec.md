# Terminax v1 spec

Vocabulary follows `GLOSSARY.md`. The reasons behind decisions are in `docs/adr/`.

## Problem

People who work on remote machines juggle PuTTY (plain, single-protocol), MobaXterm (Windows-only, closed, nagware) and Termius (subscription, cloud account). None is free, open source, private, cross-platform and beautiful at once.

## Goal

One free, GPLv3 desktop app for Linux and Windows that does local shell, SSH, SFTP, FTP/FTPS and Telnet. Its terminal must feel perfect, it must look better than anything else in the category, and it must make no network call the user didn't start.

## Users and stories

1. As a sysadmin, I open a local shell or an SSH Session in under a second and vim, tmux and htop render exactly as they do in a native terminal.
2. As a MobaXterm user, I import my sessions and find a File Panel beside my SSH Pane that follows my `cd`.
3. As a PuTTY user on Windows, I import my saved sessions from the registry and keep my Pageant keys.
4. As a privacy-minded user, I route a Profile through Tor with one toggle, and a stolen laptop reveals none of my hosts.
5. As someone on a hostile network, I open a Burner Session that leaves nothing on disk.
6. As a fleet operator, I split a Tab into four Panes and use Broadcast Input to type one command into all of them.
7. As a user moving files, I drag files into the File Panel and watch progress, pause and retry in the Transfer Queue.
8. As someone looking after a server, I see its CPU, memory, disk and network traffic at a glance under my SSH Pane, without installing anything on it.
9. As a user who cares about looks, I pick from hand-tuned themes or import my iTerm2 or Windows Terminal scheme, and the whole window recolors to match.

## Scope (v1)

**Sessions**
- Local shell through a PTY (ConPTY on Windows).
- SSH: password, keys, keyboard-interactive and agent logins (ssh-agent, Pageant); jump hosts; local, remote and dynamic port forwarding.
- SFTP through the File Panel and Transfer Queue; open a remote file in a local editor and upload it on save.
- FTP and FTPS (explicit and implicit) in the File Panel.
- Serial consoles.
- X11 forwarding over SSH.
- RDP and VNC in a Tab, through the same Proxy Routes.
- Opt-in session logs per Profile (ADR 0018).
- Telnet, with a plaintext warning on connect until the user turns it off for that Profile (it comes back when the Profile changes); plain FTP the same.

**Workspace**
- Tabs, Panes split horizontally and vertically, drag to resize.
- A Profile sidebar with folders and tags; command palette (Ctrl+Shift+P: plain Ctrl+K is readline's kill-line).
- Broadcast Input across chosen Panes.
- Server Stats under each SSH Pane: CPU, memory, load, disk use and network traffic of a Linux host, read over the same connection (on by default, can be turned off globally and per Profile).
- Workspace restore on restart (on by default; never restores Burner Sessions).
- Snippets: saved commands with variables, run from the palette or a button bar, globally or per Profile.
- A compose pane for drafting multi-line input, sent to one Pane or to the Broadcast Panes.
- Highlight rules and triggers on terminal output.
- Macro recording and replay.
- Custom key bindings.

**Terminal**
- xterm.js 6 with WebGL and a DOM fallback, ligatures, Unicode graphemes, clickable links, inline images (Sixel/iTerm2), in-buffer search.
- Shell integration: current folder (OSC 7), prompt marks (OSC 133), jump to previous or next command.
- Bundled JetBrains Mono and Geist Mono with Nerd Font icons.

**Look**
- Graphite base with one accent; custom title bar.
- About 12 built-in themes; import iTerm2 (`.itermcolors`), Windows Terminal (JSON) and base16 (YAML) schemes.
- The window colors are derived from the active terminal theme.

**Privacy and security**
- Vault: master password through Argon2id, then XChaCha20-Poly1305. It holds Profiles, history, Known Hosts, passwords and keys. Optional OS keychain unlock.
- Known Hosts: fingerprint dialog on first contact; a changed key is a hard block.
- Proxy Routes: SOCKS5, and Tor built in via `arti` (bootstrapped lazily) or the user's own Tor service.
- Burner Sessions: Known Hosts kept in memory only, no history, no logs, never restored.
- No telemetry; update checks opt-in; no AI.

**Importers**: PuTTY (Windows registry), `~/.ssh/config`, MobaXterm `.mxtsessions`.

**Distribution**: AppImage, .deb, .rpm and AUR on Linux; MSI and winget on Windows; signed with SignPath; Tauri updater fed by GitHub Releases.

**Minimums**: Windows 10 1809+; Linux with WebKitGTK 4.1 (Ubuntu 22.04+, Fedora 38+, Arch).

## Out of scope (v1)

Android and macOS, Mosh, Rlogin, XDMCP, an embedded X server (Windows users run VcXsrv or WSLg), cloud sync (later, end-to-end encrypted only), AI features, a plugin system.

## Architecture

```
crates/terminax-core   protocols, PTY, Vault, Known Hosts, Proxy Routes, importers; no Tauri dependency
crates/terminax-tor    arti wrapper exposing a local SOCKS-style connector
src-tauri/             thin: Tauri commands plus a byte channel per Session
ui/                    React, Tailwind v4, shadcn/ui, Motion, xterm.js
```

**Session seam (the core's main interface):** every protocol implements one trait: open the Session, stream output bytes, write input bytes, resize, close, and report status. Terminal-style Sessions (local, SSH, Telnet) and file-style Sessions (SFTP, FTP) sit behind separate traits. The UI never knows which protocol it is talking to.

**Byte path:** PTY or socket, then a Rust task, then a Tauri `Channel<Vec<u8>>` (raw bytes, never JSON strings), then `term.write(Uint8Array)`. Flow control relies on xterm's write callback: the UI acknowledges every N KB, and Rust pauses reading while the unacknowledged total is over a high-water mark. This is what keeps `cat` of a 100 MB file from freezing the UI.

**Storage:** `config.toml` in the OS config folder holds only non-sensitive UI settings. Everything else is in `vault.bin`, which has a versioned header and is written atomically (temp file, fsync, rename).

## Release checks (blocking)

- vim, tmux, htop, btop, mc and fzf render correctly: borders, colors, mouse, resizing.
- `vttest` core screens (1, 2, 3 and 8) pass.
- The Unicode fixture lines up: emoji ZWJ sequences, CJK wide characters, combining marks.
- Input lag (keypress to glyph) under 10 ms for the local shell on the reference machines.
- `cat` of a 100 MB file: the UI stays responsive, and Ctrl+C stops it within 200 ms.
- Checked on Windows 11, Linux Wayland and Linux X11, with WebGL and with the DOM fallback.
- `cargo clippy -- -D warnings`, `cargo audit`, `pnpm audit --prod`, `gitleaks` and the license check are clean.

## Milestones

| | Contents | Exit criteria |
|---|---|---|
| M1 | Local shell, the terminal, design system, themes, Tabs and Panes, settings | Release checks pass for the local shell |
| M2 | SSH, Vault and unlock screen, Known Hosts, Profiles sidebar, command palette | Can SSH into real hosts with password, key and agent logins |
| M3 | File Panel, SFTP, Transfer Queue | Move 10 GB with resume, the panel follows `cd` |
| M4 | FTP/FTPS, Telnet, the three importers, Server Stats | Import real PuTTY and MobaXterm exports |
| M5 | Proxy Routes (SOCKS5 and Tor), port forwarding, Broadcast Input, Burner Sessions, workspace restore | A Tor Profile connects; Burner leaves no files (checked by diffing the disk) |
| M6 | Snippets and button bar, compose pane, highlight rules and triggers, remote file editing, session logs, macros, shared logins and bulk edit, key bindings | Every gap in `docs/research/premium-gap.md` rows 1–8 is closed |
| M7 | Serial, X11 forwarding, RDP and VNC in a Tab | Each connects to a real device or server, through a Proxy Route where the protocol allows |
| M8 | Packaging, signing, updater, docs site | Signed installers on GitHub Releases |

M1 to M6 are ticketed in `docs/tickets/`. Later milestones get ticketed when the one before lands.
