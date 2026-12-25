# M3-01 SFTP core and the FileSession trait

**Status:** done (2026-12-24)

**Blocked by:** none (M2 has landed)

The file-style half of the Session seam (ADR 0008).
- A `FileSession` trait in `terminax-core`: list a folder, stat, open for read and write at an offset, rename, remove (file and empty folder), mkdir, chmod, realpath. Errors carry the path and a plain reason (permission denied, not found, exists, connection lost), never raw protocol codes.
- `SftpSession` implements it through `russh-sftp` on a second channel of an open SSH Session's connection; no second login. It stays usable while the shell runs, and closes when that SSH Session closes.
- Listing is streamed: a folder with 50,000 entries arrives in batches, and the UI gets the first batch at once.
- Symlinks are shown as links with their target; following one is an explicit step.
- Tauri commands: `sftp_open(session_id)`, `sftp_list`, `sftp_stat`, `sftp_rename`, `sftp_remove`, `sftp_mkdir`, `sftp_chmod`. Paths are opaque strings from the server; never joined with local paths.

## Acceptance
- Against the in-process fixture (extended with an SFTP subsystem) and the OpenSSH containers (M2-07): list, stat, rename, remove, mkdir, chmod and realpath are tested, including permission denied and a missing path.
- A folder of 50,000 files lists in under 2 s over the loopback container, with the first batch shown in under 200 ms.
- File names that are not valid UTF-8, contain newlines, or start with `-` round-trip unchanged.
- Opening SFTP on a server without the subsystem fails with "This server does not offer SFTP", and the shell keeps working.
