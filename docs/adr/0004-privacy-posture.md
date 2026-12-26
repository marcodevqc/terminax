# Privacy posture: zero network calls the user didn't start, everything sensitive in the Vault

Terminax makes no network call the user didn't start. Update checks are opt-in, there is no telemetry, and there are no AI features, since AI would send terminal content to a third party. Profiles, history and Known Hosts all live inside the encrypted Vault, not only passwords and keys, because hostnames and usernames alone reveal who someone connects to. Tor is built in through `arti` so that routing a Profile through Tor needs no separate install.

## Consequences

- The app cannot list or search Profiles until the Vault is unlocked, so the first screen is the unlock screen.
- Terminax writes no log the user did not ask for: a session log is opt-in per Profile and never kept for a Burner Session (ADR 0018).
- Bundling `arti` makes the binary larger. Tor bootstraps lazily, only when a Proxy Route uses it.
