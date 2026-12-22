# M2-05 Key, agent and keyboard-interactive logins

**Blocked by:** M2-04

- Private keys: import OpenSSH-format Ed25519, ECDSA and RSA keys (encrypted or not) into the Vault, or reference a key file on disk. Ask for the passphrase at connect time, with an opt-in to save it. Show each key's public fingerprint and let the user copy the public key.
- Generate a new Ed25519 key in the app.
- Agent: `SSH_AUTH_SOCK` on Linux; the OpenSSH agent pipe and Pageant on Windows.
- Keyboard-interactive: render the server's prompts (including one-time codes) in a dialog; echo-off prompts are masked.
- Try methods in the order the Profile sets, and say which one succeeded.

## Acceptance
- In-process server tests for each key type, an encrypted key with right and wrong passphrases, agent login, and a two-prompt keyboard-interactive flow.
- Pageant and the Windows OpenSSH agent are checked by hand on Windows 11 and noted in the release checklist.
