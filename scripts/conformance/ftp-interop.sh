#!/usr/bin/env bash
# FTP interop suite: start vsftpd and ProFTPD (scripts/conformance/ftp), run
# crates/terminax-core/tests/ftp_interop.rs against them, then remove them.
# Needs Docker with Compose.
set -euo pipefail
cd "$(dirname "$0")/../.."
compose=(docker compose -f scripts/conformance/ftp/compose.yaml)

cleanup() {
  if [[ ${failed:-0} == 1 ]]; then "${compose[@]}" logs --no-color | tail -50; fi
  "${compose[@]}" down --volumes --timeout 1 >/dev/null 2>&1 || true
}
trap cleanup EXIT

"${compose[@]}" up --detach --build
for port in 2121 2122 2123 2990; do
  for _ in $(seq 100); do
    # Ready once the port accepts a connection.
    if timeout 1 bash -c "exec 3<>/dev/tcp/127.0.0.1/$port" 2>/dev/null; then continue 2; fi
    sleep 0.2
  done
  echo "FTP server on port $port did not start" >&2
  failed=1
  exit 1
done

# The SOCKS5 proxy (scripts/conformance/socks): 1080 open, 1081 with a login.
for port in 1080 1081; do
  for _ in $(seq 100); do
    if timeout 1 bash -c "exec 3<>/dev/tcp/127.0.0.1/$port" 2>/dev/null; then continue 2; fi
    sleep 0.2
  done
  echo "SOCKS proxy on port $port did not start" >&2
  failed=1
  exit 1
done

TERMINAX_INTEROP=1 cargo test -p terminax-core --test ftp_interop -- --nocapture --test-threads 1 "$@" || { failed=1; exit 1; }
