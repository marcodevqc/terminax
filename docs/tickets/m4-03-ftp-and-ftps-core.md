# M4-03 FTP and FTPS core

**Status:** done (2026-12-24)

**Blocked by:** M4-01

A `FileSession` for FTP and FTPS in `terminax-core`, per ADR 0010, so the File Panel and the Transfer Queue work over it unchanged.
- `suppaftp` with tokio and rustls (ring). Explicit (`AUTH TLS`) and implicit (990) FTPS, `PROT P` for data; plain FTP.
- Check first that suppaftp can run over a stream we hand it (for Proxy Routes in M5); if it cannot, say so in the ADR before building on it.
- Passive only (`EPSV`, then `PASV`); a `PASV` address other than the control connection's is replaced by it.
- Listing: `MLSD` when offered, else `LIST` parsed in Unix and DOS formats; unparseable lines become plain files; names kept as raw bytes (`OPTS UTF8 ON` when offered).
- Operations: list, stat (`MLST` or `SIZE` and `MDTM`), read and write at an offset (`REST`, `APPE`), rename, remove, mkdir, rmdir, chmod (`SITE CHMOD`, reported as unsupported when refused), set modification time (`MFMT` when offered).
- One control connection per FTP Session, plus one data connection per running Transfer up to the Transfer limit; a dropped control connection is `ConnectionLost`, so Transfers wait and resume as with SFTP.
- TLS trust: ask once with the SHA-256 fingerprint (no system trust, see ADR 0010); trusted certificates are Known Hosts of kind TLS; a changed certificate is a hard block.

## Acceptance
- Unit tests for the `LIST` parser over real-world samples (vsftpd, ProFTPD, Pure-FTPd, IIS, FileZilla Server) and hostile lines (huge, control characters, `..`, missing fields).
- The transfer engine's tests (resume at several offsets, cancel, conflicts, hostile names) pass over FTP and FTPS against the containers.
- A `PASV` reply pointing at another host is not followed (test).
