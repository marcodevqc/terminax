# M4-04 FTP and FTPS in the workspace

**Status:** done (2026-12-24)

**Blocked by:** M4-03

- Opening an FTP or FTPS Profile opens a Tab whose Pane is a full-width File Panel (no terminal), with the same toolbar, keyboard, context menu, drag and drop, and Transfer Queue as beside an SSH Pane.
- Login: password from the Vault when saved, else asked (with "Save in the Vault"), or anonymous. The plain-FTP warning (as for Telnet) shows before connecting to a plain FTP Profile, until the user turns it off for that Profile.
- The certificate question for FTPS uses the existing Known Host dialog with a "TLS certificate" heading and the fingerprint in monospace.
- Things FTP cannot do are disabled with a reason in the tooltip (for example Permissions when `SITE CHMOD` is refused), never hidden.
- The status bar shows the protocol and whether the connection is encrypted (FTPS) or not (FTP).

## Acceptance
- Screenshots of an FTPS Tab with a Transfer running and of the certificate question; console clean.
- A dropped control connection shows "Reconnecting" and running Transfers resume after it, as with SFTP.
