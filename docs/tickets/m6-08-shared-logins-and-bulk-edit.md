# M6-08 Shared logins and editing many Profiles

**Status:** done (2026-12-25)

**Blocked by:** none

- A Login is a named user, login methods and key, kept in the Vault; a Profile can use one instead of its own fields. Changing the Login changes every Profile that uses it.
- Select several Profiles in the sidebar and edit the fields they share (folder, tags, colour, Login, route, Server Stats) in one dialog; mixed values show as mixed and stay unchanged unless edited.
- Imported Profiles can be grouped into a Login.

## Acceptance
- Vault round trip with a Login, including an M5 Vault; deleting a Login in use asks and falls back to each Profile's own fields.
- Bulk edit leaves untouched fields exactly as they were.
