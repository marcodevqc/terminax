# M2-02 Unlock screen, lock and keychain unlock

**Status:** done (2026-12-22)

**Blocked by:** M2-01

- First run: a "Create your Vault" view (password, confirmation, a strength meter, and a plain warning that a lost password cannot be recovered).
- Later runs: an unlock view. The local shell works without unlocking; only Profiles and SSH need the Vault.
- Lock now (Ctrl+Shift+L), auto-lock after an idle time set in Settings (default 15 min), and lock on OS sleep. Locking drops secrets from memory; live Sessions keep running.
- Optional "Unlock with system keychain" (`keyring`: Secret Service on Linux, Credential Manager on Windows), off by default, that stores the data key only.
- Change master password in Settings.

## Acceptance
- Keyboard-complete; focus starts in the password field; errors are inline, never a toast; a visible loading state while Argon2 runs (off the UI thread).
- Wrong password shows an inline error and adds a growing delay after 3 failures.
- With the keychain enabled, restart unlocks without a prompt; disabling it deletes the keychain entry.
- Passes an impeccable critique at 1280×800 in both a dark and a light theme.
