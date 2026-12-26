# M2-07 SSH interop suite in CI

**Status:** done (2026-12-22)

**Blocked by:** M2-04

A Linux CI job that starts OpenSSH servers in containers and drives `terminax-core` against them: password, each key type, agent (a throwaway `ssh-agent`), keyboard-interactive (PAM with a scripted second prompt), a Jump Host, a changed host key, and a 100 MB `cat` with Ctrl+C.

## Acceptance
- The job runs on every PR in under 5 minutes and fails on any regression.
- The suite also runs locally with one command, documented in `scripts/conformance/README.md`.
