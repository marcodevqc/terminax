#!/usr/bin/env bash
# SSH interop suite: start two OpenSSH servers (scripts/conformance/ssh), run
# crates/terminax-core/tests/interop.rs against them, then remove them.
# Needs Docker with Compose, and ssh-agent (OpenSSH client).
set -euo pipefail
cd "$(dirname "$0")/../.."
compose=(docker compose -f scripts/conformance/ssh/compose.yaml)

cleanup() {
  if [[ ${failed:-0} == 1 ]]; then "${compose[@]}" logs --no-color | tail -50; fi
  "${compose[@]}" down --volumes --timeout 1 >/dev/null 2>&1 || true
}
trap cleanup EXIT

"${compose[@]}" up --detach --build
for port in 2231 2232; do
  for _ in $(seq 100); do
    # Ready once sshd sends its banner.
    if banner=$(timeout 1 bash -c "exec 3<>/dev/tcp/127.0.0.1/$port && head -c 4 <&3" 2>/dev/null) && [[ $banner == SSH- ]]; then
      continue 2
    fi
    sleep 0.2
  done
  echo "sshd on port $port did not start" >&2
  failed=1
  exit 1
done

# TERMINAX_RELEASE=1 builds optimized, for throughput numbers (transfer-10g.sh).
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

for _ in $(seq 100); do
  if timeout 1 bash -c "exec 3<>/dev/tcp/127.0.0.1/6099" 2>/dev/null; then break; fi
  sleep 0.2
done

TERMINAX_INTEROP=1 cargo test ${TERMINAX_RELEASE:+--release} -p terminax-core --test interop -- --nocapture "$@" || { failed=1; exit 1; }
