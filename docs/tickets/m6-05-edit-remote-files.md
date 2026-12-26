# M6-05 Edit a remote file in a local editor

**Status:** done (2026-12-25)

**Blocked by:** none

- In the File Panel, "Edit" opens a file over SFTP or FTP in the user's editor (system default, or a chosen program in Settings).
- The copy sits in a private temporary folder; each save uploads it back through the Transfer engine, and the Pane shows "Editing name, saved 12:03".
- If the remote file changed since it was opened, the upload asks before overwriting.
- Closing the Pane or the Session deletes the copy; Burner Sessions do the same, and their copies never outlive the app.

## Acceptance
- Tests for save-detects-upload, the remote-changed check, and the copy being deleted on close and on app exit.
- A 10 MB file round-trips byte for byte.
