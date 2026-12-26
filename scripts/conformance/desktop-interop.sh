#!/usr/bin/env bash
# Desktop interop suite (M7-08): start TigerVNC and xrdp (scripts/conformance/desktop), run
# crates/terminax-core/tests/desktop_interop.rs against them, then remove them.
# Needs Docker with Compose.
set -euo pipefail
cd "$(dirname "$0")/../.."
compose=(docker compose -f scripts/conformance/desktop/compose.yaml)

cleanup() {
  if [[ ${failed:-0} == 1 ]]; then "${compose[@]}" logs --no-color | tail -80; fi
  "${compose[@]}" down --volumes --timeout 1 >/dev/null 2>&1 || true
}
trap cleanup EXIT

"${compose[@]}" up --detach --build
for port in 5901 3390; do
  for _ in $(seq 150); do
    if timeout 1 bash -c "exec 3<>/dev/tcp/127.0.0.1/$port" 2>/dev/null; then continue 2; fi
    sleep 0.2
  done
  echo "port $port did not open" >&2
  failed=1
  exit 1
done

TERMINAX_INTEROP=1 cargo test -p terminax-core --test desktop_interop -- --nocapture --test-threads 1 "$@" || { failed=1; exit 1; }
