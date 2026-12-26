# M2-05 Key, agent and keyboard-interactive logins

**Status:** done (2026-12-22)

**Blocked by:** M2-04

- Private keys: import OpenSSH-format Ed25519, ECDSA and RSA keys (encrypted or not) into the Vault, or reference a key file on disk. Ask for the passphrase at connect time, with an opt-in to save it. Show each key's public fingerprint and let the user copy the public key.
- Generate a new Ed25519 key in the app.
- Agent: `SSH_AUTH_SOCK` on Linux; the OpenSSH agent pipe and Pageant on Windows.
- Keyboard-interactive: render the server's prompts (including one-time codes) in a dialog; echo-off prompts are masked.
- Try methods in the order the Profile sets, and say which one succeeded.

## Acceptance
- In-process server tests for each key type, an encrypted key with right and wrong passphrases, agent login, and a two-prompt keyboard-interactive flow.
- Pageant and the Windows OpenSSH agent are checked by hand on Windows 11 and noted in the release checklist.

## Notes
- Only OpenSSH-format private keys are accepted; PEM/PKCS#8/PuTTY keys get a message to convert them with `ssh-keygen -p -f <file>`.
- A key referenced by path is read each time it is used; its fingerprint in the Vault is the one seen when it was added.
- Prompts the server sends (keyboard-interactive) are labelled "Asked by the server at …", so a server cannot pass its questions off as Terminax's own; they never offer to save.
- The agent tries at most 4 of its keys, leaving room for later methods within the server's attempt limit.
