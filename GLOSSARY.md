# Terminax

A free, open-source desktop client for remote and local terminals, remote desktops and file transfer: SSH, SFTP, FTP/FTPS, Telnet, serial, RDP, VNC and the local shell, all in one app.

## Connections

**Profile**:
A saved recipe for reaching one host over one protocol: address, login method and **Proxy Route**.
_Avoid_: Bookmark, connection, saved session, host

**Session**:
One live connection started from a **Profile**, or from the local shell. One **Profile** can have many **Sessions** open at once.
_Avoid_: Connection, instance

**File Session**:
A **Session** that moves files rather than showing a terminal: SFTP on an SSH **Session**'s connection, or FTP/FTPS on its own. The **File Panel** and the **Transfer Queue** work with either.
_Avoid_: Remote, file connection

**Desktop Session**:
A **Session** that shows a remote desktop on a canvas instead of a terminal: RDP to Windows (and xrdp), or VNC. It can go through a **Jump Host** and a **Proxy Route** like an SSH **Session**.
_Avoid_: Remote desktop connection, viewer, RDP session (when VNC is meant too)

**Serial Session**:
A **Session** on a serial line (a COM port or `/dev/tty*`) instead of the network, made from a Serial **Profile**.
_Avoid_: Console session, COM session

**X11 forwarding**:
An SSH **Session** carrying the remote programs' windows to this computer's X server. Untrusted (the default) gives them a cookie limited by the X server's SECURITY extension; trusted gives them full access to the display.
_Avoid_: X tunnel, X server (Terminax ships none)

**Burner Session**:
A **Session** that leaves no trace on disk: no history, no saved host keys, no logs.
_Avoid_: Incognito, private mode, anonymous session

**Proxy Route**:
The chain of proxies (SOCKS5, Tor) that a **Session**'s traffic passes through before it reaches the host.
_Avoid_: Tunnel, jump

**Jump Host**:
An SSH host a **Session** hops through to reach its target, set in the **Profile**. Unlike a **Proxy Route**, the hop is itself an SSH login.
_Avoid_: Bastion, ProxyJump (outside SSH config import)

**Port Forward**:
A port that an SSH **Session** carries across its connection: local (a port here reaches a host beyond the server), remote (a port on the server reaches one here) or dynamic (a SOCKS5 port here, with the server making the connections). It lives only as long as its **Session**.
_Avoid_: Tunnel (too vague), port mapping

## Workspace

**Tab**:
A top-level slot in the window that holds one or more **Panes** in a split layout.

**Pane**:
A region of a **Tab** that shows exactly one **Session**.
_Avoid_: Window, split, terminal

**File Panel**:
A file browser docked beside an SSH **Pane** that follows the current folder of the remote shell.
_Avoid_: SFTP browser, explorer

**Broadcast Input**:
A mode in which keystrokes typed in one **Pane** are sent to several chosen **Panes** at once.
Only what the user types or pastes is sent on; mouse input and the terminal's own replies stay in their **Pane**.
_Avoid_: MultiExec, sync input

**Snippet**:
A saved command, with optional variables, typed into a **Pane** from the palette or the button bar; it runs only if it says to.
_Avoid_: Macro (that is a recording), alias

**Highlight rule**:
A pattern whose matches in a **Pane**'s output are coloured as they are drawn.
_Avoid_: Syntax highlighting, colouriser

**Trigger**:
A pattern with an action (notify, bell, or type text) that fires once for each finished line of output that matches it.
_Avoid_: Expect script, auto-response

**Login**:
A named user, SSH login methods and key kept in the **Vault** and shared by SSH **Profiles**; saving it changes every Profile that uses it, and deleting it leaves each with those fields as its own.
_Avoid_: Credential, account, identity

**Macro**:
A **Snippet** recorded from what was typed into a **Pane**, replayed line by line; `{{wait:text}}` lines wait for output, and a line typed without echo is kept as `{{password}}`.
_Avoid_: Script, expect script

**Session log**:
A file, in a folder the user picked, of what one **Session** showed: plain text as it read on screen (optionally timed per line) or raw bytes for replay. On only when asked for, per **Profile** or per open **Pane**; never for a **Burner Session** (ADR 0018).
_Avoid_: Transcript, recording, audit log

**Server Stats**:
Live CPU, memory, load, disk and network figures of the host an SSH **Pane** is connected to, read over that **Session** and kept only in memory.
_Avoid_: Monitoring, remote monitor, telemetry (telemetry is data about the user sent elsewhere; Terminax has none)

**Transfer Queue**:
The ordered list of uploads and downloads waiting, running or finished, across all **Sessions**.

**Transfer**:
One upload or download in the **Transfer Queue**. Copying a folder is one **Transfer** that holds many files.
_Avoid_: Job, task, copy

## Security

**Vault**:
The encrypted store of passwords and private keys, unlocked with a master password.
_Avoid_: Keychain, keystore, credential store

**Known Host**:
A host key fingerprint the user has explicitly trusted for an address.
