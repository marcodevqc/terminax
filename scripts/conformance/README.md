# Terminal conformance

Run these inside a Terminax Pane on every release (see `docs/release-checklist.md`).
Run each one twice: Settings, Terminal, Renderer set to WebGL, then to DOM.

| Fixture | Command | Pass when |
|---|---|---|
| Unicode widths | `cat scripts/conformance/unicode.txt` | Every row's final `\|` sits under the ruler's. |
| Colour and attributes | `sh scripts/conformance/colors.sh` | The gradient is smooth; every attribute is visible; the OSC 8 link opens on Ctrl+click only. |
| Shell-integration marks | `sh scripts/conformance/marks.sh` | 3 amber marks in the scrollbar; Ctrl+Shift+Up/Down jumps; Ctrl+Shift+O copies `output 3, line 1..3`. |
| Throughput | `sh scripts/conformance/flood.sh` | The window stays responsive; Ctrl+C stops output within 200 ms. |
| vttest | `vttest` (`pacman -S vttest`, `apt install vttest`) | Screens 1, 2, 3 and 8 match their on-screen descriptions. |

Automated equivalents in `cargo test -p terminax-core`: `backpressure_bounds_unacked_bytes`
(memory stays bounded under a slow UI) and `ctrl_c_stops_a_flood` (under 200 ms, Unix).

## SSH interop

```sh
scripts/conformance/ssh-interop.sh
```

Starts two OpenSSH servers in containers (`scripts/conformance/ssh/`, bound to 127.0.0.1:2231
and :2232), runs `crates/terminax-core/tests/interop.rs` against them, then removes them. Needs
Docker with Compose and `ssh-agent`. It covers password, each key type, an encrypted key with a
wrong then right passphrase, a real `ssh-agent`, keyboard-interactive (PAM: password, then a
TOTP code), a Jump Host, a changed host key, and Ctrl+C during a 100 MB `cat`. CI runs it on
every PR (`ssh-interop` job). Extra arguments go to the test binary, e.g. `ssh-interop.sh jump_host`.
Without the script, `cargo test` skips these tests.

It also covers SFTP on the shell's own connection: list, stat, rename, mkdir, chmod and realpath,
names that are not UTF-8 or hold a newline, a permission-denied folder, 50,000 entries listed
(first batch under 200 ms, all under 2 s), and SFTP through a Jump Host. Then a 1 GB file goes
down and back up through the Transfer engine; each way the connection is cut half-way (carol's
`sshd` processes are killed, so the TCP connection drops), the engine reconnects as a Pane
would and resumes, and the copies are compared by SHA-256. Memory may grow by at most 64 MB.

## The 10 GB transfer check (M3 exit)

```sh
scripts/conformance/transfer-10g.sh
```

The same transfer test, built optimized: 10 GB each way with two forced disconnects, verified
by SHA-256, then an uncut run each way timed against OpenSSH's own `sftp` client on the same
file. It prints MB/s for both and fails below 80%. Needs the OpenSSH `sftp` client and about
25 GB free in `$TMPDIR` (point it at a disk, not a small tmpfs) plus room for Docker. Run it
on Linux and on Windows (Git Bash with Docker Desktop) before calling a milestone with
transfers done, and paste its last lines into the PR. `TERMINAX_TRANSFER_MB` and
`TERMINAX_CUTS` change the size and the number of cuts.

## FTP interop

```sh
scripts/conformance/ftp-interop.sh
```

Starts vsftpd (plain on 127.0.0.1:2121, explicit TLS on :2122, implicit TLS on :2990; `LIST`
only) and ProFTPD (explicit TLS and `MLSD` on :2123) in containers (`scripts/conformance/ftp/`),
runs `crates/terminax-core/tests/ftp_interop.rs` against them, then removes them. It covers
listing (dot files, links, names that are not UTF-8), edits, anonymous and wrong-password logins,
certificate trust (unknown, trusted, changed), Transfer Queue round trips paused part-way in
each direction on each server, an upload ProFTPD will not let resume (`APPE` refused), and cancel,
conflicts and hostile names (`..\\`, drive letters, device names, escape codes) on vsftpd. Both servers offer `EPSV`, which names no address; the `PASV` fallback (and that the address a `PASV` reply names is ignored, ADR 0010) is tested against a scripted server in `crates/terminax-core/src/ftp/tests.rs`. Without the script, `cargo test`
skips these tests.

## Telnet interop

```sh
scripts/conformance/telnet-interop.sh
```

Starts busybox `telnetd` in a container (`scripts/conformance/telnet/`, 127.0.0.1:2323), runs
`crates/terminax-core/tests/telnet_interop.rs` against it, then removes it. It logs in with a
password, checks that the window size (NAWS) reached the shell before it started and again
after a resize, that vim and htop see the size and follow a resize while they run (vim reports
`&lines`/`&columns`; every cursor move of htop's redraw stays inside the new size), that 0xFF
goes through unharmed in both directions, and that `exit` ends the Session. Without the script, `cargo test` skips it.

## Proxy Routes (SOCKS5)

Each interop script above also starts a SOCKS5 proxy (Dante, `scripts/conformance/socks/`, on
the host network, listening on 127.0.0.1:1080 with no login and :1081 with `proxyuser` /
`proxy-pw`), and each suite has a `through_a_socks5_proxy` test: SSH and SFTP through both
ports and a wrong proxy password refused; FTP control and data connections, plain and explicit
TLS, through both ports; Telnet through the port with a login. The proxy needs host networking,
so on Docker Desktop (macOS, Windows) these tests run in CI only.

## Tor

```sh
cargo test -p terminax-tor --test live -- --ignored --nocapture
```

Bootstraps arti against the live Tor network, fetches an SSH banner through an exit and reaches
an onion service. The nightly workflow runs it; it reports and does not block, because the Tor
network is not ours. A Tor Profile, built in and through your own Tor service, is checked by
hand before each release (`docs/release-checklist.md`).

## Burner exit check

```sh
scripts/conformance/burner-diff.sh
```

Snapshots the app's config, data and cache folders (hashing every file) and marks the time,
waits while you use a Burner SSH Session with SFTP and close Terminax, then lists every file in
those folders or the home folder that is new or changed. Pass when it prints
`Nothing new or changed.` Tor's own directory cache (`tor/` in the data folder) is left out.
`BURNER_IGNORE` takes a regex of paths that change on their own, such as a browser profile.
Run it on Linux and on Windows 11 (Git Bash).

## Server Stats

The SSH interop suite also runs Server Stats against its OpenSSH container
(`server_stats_match_the_server_and_leave_nothing_behind`): memory, load and a 40 MB burst over
SFTP must match the container's own `/proc` within 5%, the sampling loop must cost under 1% of
one core, nothing new may appear on the server's disk, and the loop must end with its channel.
Samples captured from Debian, Alpine (busybox `df`) and Rocky Linux containers are parser
fixtures in `crates/terminax-core/src/stats/fixtures/`; capture a new one with
`docker run --rm <image> sh -c '<stats::SCRIPT with "while :" replaced by "for i in 1 2">'`.
