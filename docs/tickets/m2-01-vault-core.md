# M2-01 Vault core

**Status:** done (2026-12-22)

**Blocked by:** none

In `terminax-core`, a `vault` module implementing ADR 0007: create, unlock, lock, save and change the password of `vault.bin`.
- Argon2id (`argon2`), XChaCha20-Poly1305 (`chacha20poly1305`), secrets in `zeroize`-on-drop types; the unlocked store never touches disk unencrypted.
- The store is a versioned, serde-serialized document with empty collections for Profiles, Known Hosts, credentials and history, ready for later tickets.
- Atomic save through `fsutil::write_atomic`, keeping `vault.bin.bak` until the new file reads back.
- Errors say *which* thing failed without leaking data: wrong password, damaged file, newer format.

## Acceptance
- Round trip: create, save, reopen with the password gives an identical store.
- A wrong password, a flipped byte in the header or body, and a truncated file each fail cleanly, with no panic and no partial data.
- A file written by a newer format version is refused with a "newer version" error, never overwritten.
- Changing the password re-wraps the data key under a fresh salt; the old password stops working.
- Unlock with default parameters takes 0.3–1 s on the CI runner (measured in the test log).
