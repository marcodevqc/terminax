#!/usr/bin/env bash
# The M3 exit check: move 10 GB each way through the Transfer engine with two forced
# disconnects, verify by SHA-256, and compare throughput with OpenSSH's `sftp`.
# Needs what ssh-interop.sh needs, the OpenSSH `sftp` client, and about 25 GB free in the
# temp folder plus as much for Docker. Run on Linux and on Windows (Git Bash, Docker Desktop).
set -euo pipefail
cd "$(dirname "$0")/../.."

free_kb=$(df -Pk "${TMPDIR:-/tmp}" | awk 'NR==2 {print $4}')
if (( free_kb < 25 * 1024 * 1024 )); then
  echo "Need about 25 GB free in ${TMPDIR:-/tmp} (have $((free_kb / 1024 / 1024)) GB)." >&2
  exit 1
fi

export TERMINAX_TRANSFER_MB=${TERMINAX_TRANSFER_MB:-10240}
export TERMINAX_CUTS=${TERMINAX_CUTS:-2}
export TERMINAX_COMPARE_SFTP=1
export TERMINAX_RELEASE=1
exec scripts/conformance/ssh-interop.sh transfers_survive_cut_connections_byte_identical
