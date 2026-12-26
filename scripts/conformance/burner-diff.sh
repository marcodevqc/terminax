#!/usr/bin/env bash
# Burner exit check (M5-07, ADR 0015): snapshot what Terminax could write, let a person use a
# Burner Session, then list every file that is new or changed. Nothing should be.
#
#   scripts/conformance/burner-diff.sh
#
# It waits while you, in Terminax: open a Burner SSH Session (sidebar menu > Open as Burner, or
# the palette's Burner quick connect), trust the host, log in, run a command, open the File
# Panel, download and upload a file, then close the Tab. Use a Profile with a Session log on
# (M6-06, ADR 0018): the Burner Session must still write no log. Close Terminax too, so it writes
# what it would write on exit, then press Enter here. For M7, run it again around a Burner RDP
# Session: trust the certificate, log in, copy text both ways, close the Tab.
#
# Linux, macOS and Windows 11 (Git Bash). Set BURNER_IGNORE to an extended regex of paths that
# change on their own (a browser profile, shell history from typing this command), for example
#   BURNER_IGNORE='/\.cache/mozilla/|/\.bash_history$' scripts/conformance/burner-diff.sh
# A Burner Session through Tor updates Tor's directory cache under the app data folder: that is
# not about the Session, and is left out (tor/).
set -euo pipefail

id=app.terminax
case "$(uname -s)" in
  Linux*) app=("${XDG_CONFIG_HOME:-$HOME/.config}/$id" "${XDG_DATA_HOME:-$HOME/.local/share}/$id" "${XDG_CACHE_HOME:-$HOME/.cache}/$id") ;;
  Darwin*) app=("$HOME/Library/Application Support/$id" "$HOME/Library/Caches/$id" "$HOME/Library/WebKit/$id") ;;
  MINGW* | MSYS* | CYGWIN*) app=("$(cygpath -u "$APPDATA")/$id" "$(cygpath -u "$LOCALAPPDATA")/$id") ;;
  *) echo "unsupported system: $(uname -s)" >&2; exit 2 ;;
esac

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
ignore=${BURNER_IGNORE:-'^$'}

# Every file in the app folders, with its hash: content changes show even when mtime lies.
hashes() {
  for d in "${app[@]}"; do
    if [[ -d $d ]]; then find "$d" -type f ! -path '*/tor/*' -print0; fi
  done | sort -z | xargs -0 -r sha256sum
}

hashes >"$work/before"
touch "$work/marker"
sleep 1 # mtimes have one-second resolution on some file systems

echo "Snapshot taken of:"
printf '  %s\n' "${app[@]}" "$HOME (files newer than now)"
read -r -p "Use a Burner Session now (see the top of this script), close Terminax, then press Enter. "

hashes >"$work/after"
changed=$(diff "$work/before" "$work/after" | grep -E '^[<>]' | awk '{ $1=""; $2=""; sub(/^  /, ""); print }' | sort -u || true)
# Anything else in the home folder written since the snapshot, outside the app folders.
newer=$(find "$HOME" -xdev -type f -newer "$work/marker" ! -path "$work/*" 2>/dev/null | grep -vF -e "${app[0]}" | sort || true)
for d in "${app[@]:1}"; do newer=$(grep -vF -e "$d" <<<"$newer" || true); done

found=$(printf '%s\n%s\n' "$changed" "$newer" | grep -v '^$' | grep -Ev -- "$ignore" | sort -u || true)
if [[ -n $found ]]; then
  echo "New or changed after the Burner Session:"
  sed 's/^/  /' <<<"$found"
  exit 1
fi
echo "Nothing new or changed."
