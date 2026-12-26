# M4-09 Interop CI, docs and the M4 exit check

**Status:** done (2026-12-24)

**Blocked by:** M4-02, M4-04, M4-06, M4-08

- Conformance containers next to the OpenSSH one: vsftpd with plain FTP, explicit and implicit FTPS (self-signed certificate), Pure-FTPd for a second `LIST` dialect, and a `telnetd`. The interop job runs the FTP, Telnet and Server Stats tests and stays under 10 minutes together with SSH and SFTP.
- `scripts/conformance/README.md` and `docs/release-checklist.md` gain FTP/FTPS, Telnet, Server Stats and import sections (what to try by hand on Windows and Linux).
- Spec and glossary updated if anything changed while building.

## Acceptance
- Exit check: a real PuTTY export and a real MobaXterm export (from the user) import with every SSH, Telnet and FTP session created correctly, and the created Profiles connect.
- The interop job is green on Linux; the FTP and Telnet hand checks are done on Windows 11.
