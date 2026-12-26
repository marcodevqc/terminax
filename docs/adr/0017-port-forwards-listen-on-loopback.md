# Port forwards listen on loopback unless the user says otherwise

SSH local (`-L`) and dynamic (`-D`, a SOCKS5 server, ADR 0013) forwards open a listening port on this machine. That is the one exception to "Terminax opens no listening port" (ADR 0010): the user asks for each one. They bind to `127.0.0.1` (and `::1`) by default. Binding to all interfaces is a separate choice in the forward's settings, and it warns that anyone on the network could then use the forward. Remote forwards (`-R`) ask the server to listen. The server's own `GatewayPorts` setting decides where it listens, and Terminax requests loopback unless told otherwise. A forwarded channel the server opens is accepted only for a remote forward this Session asked for, never otherwise. Forwards belong to a Profile and start with its Session, and one can also be added to a live Session for its lifetime. A forward that cannot start (port in use, refused by the server) fails on its own with that reason, and the Session keeps running. We rejected starting forwards in a separate process or "background tunnels" that outlive the Session (a forward without a visible Pane is too easy to forget).

## Consequences

- The Pane shows its forwards and their state, so an open port is never invisible.
- Burner Sessions can forward too. Their ad hoc forwards are never saved.
