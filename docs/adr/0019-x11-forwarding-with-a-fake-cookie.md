# X11 forwarding hands the server a fake cookie and opens no local port

MobaXterm's main draw is X11: remote programs opening windows on the local screen. OpenSSH's way, and ours, is to ask the server for X11 forwarding with a random fake MIT-MAGIC-COOKIE-1. The server listens on its side and opens an SSH channel per X client; Terminax reads each channel's connection setup, refuses it unless it carries the fake cookie, and swaps in a real cookie before passing the bytes to the local X server (the Unix socket for display `:N`, or TCP for `host:N`). The real cookie never reaches the server. Untrusted, the default, uses a cookie `xauth generate ... untrusted` makes for each channel (one is made when the Session opens too, to say early if `xauth` cannot), so the X server's SECURITY extension keeps remote clients from reading other windows or keystrokes; trusted uses the display's own cookie and the Profile dialog says what that gives away. Terminax ships no X server: on Windows the user runs VcXsrv or uses WSLg, and the display comes from Settings. We rejected listening on a local TCP port for X clients (ADR 0017: Terminax opens no port beyond the user's own forwards), bundling an X server (large, and not ours to maintain), and trusted by default (one hostile server could read every window).

## Consequences

- Untrusted forwarding needs `xauth` on this computer; without it, or with no display, the Session still opens and says why X11 is not forwarded.
- At most 256 X connections open per Session; more are closed.
- Burner Sessions may forward X11. `xauth` can only hand a cookie over through a file, so it writes one to the per-user runtime folder (memory on Linux; the temp folder elsewhere) and Terminax deletes it at once; nothing else is written.
