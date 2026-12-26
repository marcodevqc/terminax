# M4-07 Server Stats core

**Status:** done (2026-12-24)

**Blocked by:** none

The data behind Server Stats, per ADR 0012, in `terminax-core`.
- On a connected SSH Session, open one `exec` channel (via the Session's `Link`, as SFTP does) running the fixed sampling loop; first check `uname -s` and stop with `NotLinux` on anything else.
- Parse each sample: CPU use (total and per core) from `/proc/stat` deltas; memory used, available and total, swap used and total (`/proc/meminfo`); load averages and uptime; per-interface receive and send bytes per second from `/proc/net/dev` deltas (loopback left out, totals over the rest); for each real filesystem in `df -P -k` (no tmpfs, devtmpfs, overlay or squashfs), used and size. Rates use the time between samples as measured on our side.
- Bounded and defensive: a sample over 256 KiB, more than 512 cores, interfaces or mounts, or a number that does not parse is dropped or capped, never a panic; a channel that sends nothing for 10 s is reported as stalled.
- Events at most once per sample to the UI: `Stats { cpu, cores, mem, swap, load, uptime, net_rx, net_tx, ifaces, disks }`, plus `NotLinux`, `Stalled`, `Ended`.
- Pause and resume (stop and restart the loop) so a hidden Pane costs nothing; stop with the Session.
- Tauri: `stats_start(session_id) -> Channel`, `stats_pause`, `stats_resume`; nothing kept after the Pane closes.

## Acceptance
- Parser unit tests over captured samples from Debian, Alpine (busybox `df`), RHEL and a container, and over hostile or truncated output.
- Interop: against the OpenSSH container the figures match `free`, `/proc/loadavg` and a known `dd` network burst within 5%; nothing new appears on the server's disk (`find / -newer` before and after, excluding `/proc`, `/sys`, `/run` and logs).
- The loop's CPU cost on the server stays under 1% of one core (measured in the container).
