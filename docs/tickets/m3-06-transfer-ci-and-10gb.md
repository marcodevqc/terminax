# M3-06 Transfer tests in CI and the 10 GB check

**Status:** done (2026-12-24)

**Blocked by:** M3-04

- The SSH interop job (M2-07) gains SFTP cases: list, rename, chmod, a 1 GB upload and download each cut mid-way by restarting the container's network and then resumed, compared by SHA-256.
- A local script runs the exit check: move 10 GB each way with two forced disconnects, verify by SHA-256, and print throughput against OpenSSH `sftp`. Documented in `scripts/conformance/README.md` and added to `docs/release-checklist.md`.

## Acceptance
- The CI job stays under 8 minutes.
- The 10 GB run passes on Linux and Windows before M3 is called done (results in the M3 PR).
