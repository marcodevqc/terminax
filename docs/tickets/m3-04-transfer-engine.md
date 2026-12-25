# M3-04 Transfer engine with resume

**Status:** done (2026-12-24)

**Blocked by:** M3-01

The core of the Transfer Queue, in `terminax-core`.
- A queue of Transfers across all Sessions; 3 run at once per Session (setting), the rest wait in order.
- Upload and download of files and whole folders (one Transfer, many files), keeping modification times; permissions on upload follow the remote umask.
- Pipelined I/O per ADR 0008 (up to 64 requests of 256 KiB in flight).
- Writes go to `<name>.terminax-part` and are renamed into place when complete and the size matches, so a broken transfer never leaves a truncated file under the real name.
- Resume: a Transfer that fails or is paused continues from the part file's length, after checking the source's size and modification time have not changed (otherwise it starts over and says why). Survives a dropped connection: when the Pane reconnects, interrupted Transfers resume.
- Conflicts: ask (overwrite, skip, keep both), with "apply to all" for the rest of the Transfer.
- Pause, resume, cancel (removes the part file), retry. Progress events at most 10 per second per Transfer: bytes done, rate, ETA.
- Local paths are validated: a download never writes outside the chosen folder (names with `..`, `/`, `\`, drive letters or reserved Windows names are refused or renamed).

## Acceptance
- Unit tests over the fixture: resume after a dropped connection at several offsets yields a byte-identical file; a changed source restarts; cancel leaves nothing behind; a hostile remote name cannot escape the download folder.
- Throughput on loopback to the OpenSSH container is at least 80% of OpenSSH `sftp` for a 1 GB file.
- Memory stays flat (under 64 MB extra) during a 10 GB transfer.
