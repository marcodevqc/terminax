# What paid clients sell that Terminax does not have yet

December 2026. Compared from the vendors' public feature pages; nothing decompiled (ADR 0002).
Features are not copyrightable, so each gap below is built our own way from RFCs and open-source crates.

## Sources

- MobaXterm: https://mobaxterm.mobatek.net/features.html (Home edition limits: 12 sessions, 2 tunnels, 4 macros; Professional adds the Customizer)
- SecureCRT: https://www.vandyke.com/products/securecrt/key_features.html, https://www.vandyke.com/products/securecrt/customizable_button_bar.html
- Xshell: https://xshell.com/en/xshell/, https://netsarang.atlassian.net/wiki/x/AYBOhQ (Xshell 8 notes)
- Termius: https://termius.com/pricing, https://docs.termius.com

## Already at parity (or past it)

Tabs and split Panes; SSH, SFTP, Telnet, FTP and FTPS; Jump Hosts; local, remote and dynamic
forwards with a live manager (Xshell's "instant tunneling"); Broadcast Input (MobaXterm
multi-execution, SecureCRT command window, Xshell compose bar); master-password Vault; folders
and tags; PuTTY, MobaXterm and ssh_config import; Server Stats. No session, tunnel or macro caps.
Since M7 also serial consoles, X11 forwarding, and RDP and VNC in a Tab. Things none of them have: Tor built in, Burner Sessions, workspace restore in an encrypted Vault.

## Gaps, ranked by value for the work

| # | Feature | Who sells it | Size | Notes |
|---|---|---|---|---|
| 1 | **Done (M6-01, M6-02).** Snippets: saved commands with variables, run from palette or a button bar, per Profile or global | SecureCRT button bar, Xshell Quick Commands, Termius snippets (Pro) | S | Stored in the Vault. Can target Broadcast Panes. |
| 2 | **Done (M6-03).** Compose pane: draft multi-line input, send to this Pane or to Broadcast Panes | Xshell Compose Pane, SecureCRT command window | S | Reuses the paste guard and Broadcast. |
| 3 | **Done (M6-04).** Highlight rules and triggers: colour matching output; on a pattern, send text or notify | Xshell triggers and highlight sets, MobaXterm syntax highlighting | M | xterm decorations; triggers never send secrets. |
| 4 | **Done (M6-05).** Edit a remote file in place: open over SFTP in a local editor, upload on save | MobaTextEditor | M | Temp file deleted on close; never for Burner. |
| 5 | **Done (M6-06, ADR 0018).** Session logging to a file, opt-in per Profile, plain or with timestamps | all four | S | ADR 0004 says Terminax writes no logs: needs an ADR amendment (opt-in, off for Burner). |
| 6 | **Done (M6-07).** Macro recording and replay (keystrokes, with waits for prompts) | MobaXterm macros, Xshell script recording | M | Keystrokes only; no scripting engine. |
| 7 | **Done (M6-08).** Shared login profiles: one user and key used by many Profiles; edit many Profiles at once | Xshell authentication profiles, SecureCRT multiple session editing | M | Vault model change. |
| 8 | **Done (M6-09).** Custom key bindings | SecureCRT keyboard mapping | S | Settings page over the existing shortcut table. |
| 9 | **Done (M7-01, M7-02).** Serial consoles | MobaXterm, Xshell, SecureCRT | M | Already planned for v1.1 (`serialport` crate). |
| 10 | **Done (M7-03, ADR 0019).** X11 forwarding | MobaXterm (its core), Xshell | M on Linux, L on Windows | Linux forwards to the local display; Windows needs an X server (VcXsrv or WSLg), not ours to ship. |
| 11 | **Done (M7-04, M7-05, ADR 0020).** RDP in a Tab | MobaXterm, Xshell 8 | L | IronRDP (Rust, MIT/Apache) rendering to a canvas. Out of scope in the v1 spec. |
| 12 | **Done (M7-06, M7-07, ADR 0021).** VNC in a Tab | MobaXterm | L | RFB over the dial seam, so Proxy Routes and Tor apply. Out of scope in v1. |
| 13 | End-to-end encrypted sync of the Vault | Termius Pro | L | Spec says later, E2E only. Needs a server or a user-chosen folder. |
| 14 | Team vaults | Termius Team | XL | Needs accounts; conflicts with no-telemetry posture unless self-hosted. |

## Left out on purpose

- MobaXterm Customizer (white-label builds): Terminax is GPLv3, anyone can fork and rebrand.
- Embedded Unix tools, MobApt, network daemons (TFTP, NFS, HTTP servers): WSL and Git Bash cover
  the tools; daemons break "Terminax opens no listening port" (ADR 0010).
- Rlogin, XDMCP: insecure or obsolete. Mosh: out of scope in v1.
- Scripting engines (VBScript, Python): the spec rules out a plugin system in v1.

## Open: MobaXterm proxy fields in `.mxtsessions`

The importer cannot yet turn a MobaXterm session's proxy into a Proxy Route or a note, because
which `%`-separated field holds it is not publicly documented. Clean-room way to learn it: on a
Windows machine, create the same SSH session in MobaXterm with no proxy, then with HTTP, SOCKS4
and SOCKS5 proxies, export each, and diff the lines. Paste the four lines into
`crates/terminax-core/src/import/fixtures/` and the field can be mapped with a test.
