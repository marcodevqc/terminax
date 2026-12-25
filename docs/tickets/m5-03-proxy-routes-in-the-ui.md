# M5-03 Proxy Routes in the UI and in import

**Status:** done (2026-12-25)

**Blocked by:** M5-01, M5-02

- Profile dialog: a "Route" field (Direct, SOCKS5, Tor, My own Tor service). SOCKS5 shows host, port, user and password (saved in the Vault only if asked, like login passwords).
- The connecting overlay shows the route ("through Tor", "through socks.example.net:1080") and Tor's bootstrap progress. A route failure says it is the proxy's fault.
- The Pane's status bar and the sidebar show a small label for routed Profiles.
- Import: PuTTY's SOCKS 5 proxy (and its username) becomes a SOCKS5 route instead of a note. HTTP and SOCKS 4 proxies, `ProxyCommand` and MobaXterm proxies stay notes that say why.
- Command palette: "Open … through Tor" for the selected Profile, once only (the Profile keeps its own route).

## Acceptance
- Keyboard-complete dialog; the route field's hint explains what each choice sends where.
- Browser preview modes for bootstrapping, a failed proxy and a slow Tor start; checked at mobile and desktop widths with a clean console.
- Import tests updated: the PuTTY fixture's SOCKS 5 session imports with its route.
