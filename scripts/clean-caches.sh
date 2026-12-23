#!/usr/bin/env bash
# How large the build caches are, and with --delete, empty the ones that have grown too large.
#
# Cargo never removes what an older build left behind. On 2026-12-23 that was 1.5 TB on one Mac: the
# debug folder and the Linux container's volumes. Everything here can be rebuilt from the code. The
# next build of an emptied kind takes as long as a first one.
#
# Usage:  scripts/clean-caches.sh [--delete] [--over GB]     (default: 100 GB each)
set -euo pipefail
cd "$(dirname "$0")/.."

DELETE=0
OVER=100
while [ $# -gt 0 ]; do
  case "$1" in
    --delete) DELETE=1 ;;
    --over) OVER="${2:?--over needs a number of GB}"; shift ;;
    *) echo "usage: $0 [--delete] [--over GB]" >&2; exit 2 ;;
  esac
  shift
done
case "$OVER" in '' | *[!0-9]*) echo "--over needs a whole number of GB" >&2; exit 2 ;; esac

TARGET="${CARGO_TARGET_DIR:-$PWD/target}"
ENGINE="${DOCKER:-docker}"

report() { # name, GB
  local note=""
  [ "$2" -ge "$OVER" ] && note="  <- over $OVER GB"
  printf '%6s GB  %s%s\n' "$2" "$1" "$note"
}

# The debug folder only. target/ also holds release builds, test results and notes.
debug="$TARGET/debug"
if [ -d "$debug" ] && [ ! -L "$debug" ]; then
  gb=$(($(du -skx "$debug" 2>/dev/null | cut -f1) / 1048576))
  report "$debug" "$gb"
  if [ "$DELETE" -eq 1 ] && [ "$gb" -ge "$OVER" ]; then
    if pgrep -x cargo >/dev/null || pgrep -x rustc >/dev/null; then
      echo "Something is building, so $debug stays. Try again later." >&2
    else
      # Aside first: a build that starts now begins afresh instead of losing files halfway.
      old="$TARGET/debug-old.$$"
      mv "$debug" "$old"
      rm -rf "$old"
      echo "          deleted"
    fi
  fi
fi

# The Linux container's build folders (check-linux.sh, release-linux-docker.sh). Docker itself
# refuses to remove a volume that a container uses. Nothing here starts Docker.
if command -v "$ENGINE" >/dev/null && "$ENGINE" info >/dev/null 2>&1; then
  "$ENGINE" system df -v --format '{{range .Volumes}}{{println .Name .Size}}{{end}}' |
    { grep '^blazeviewer-target-' || true; } |
    while read -r name size; do
      gb=$(echo "$size" | awk '/TB$/ {printf "%d", $1 * 1000; next} /GB$/ {printf "%d", $1; next} {print 0}')
      report "$name (Linux)" "$gb"
      if [ "$DELETE" -eq 1 ] && [ "$gb" -ge "$OVER" ]; then
        "$ENGINE" volume rm "$name" >/dev/null && echo "          deleted"
      fi
    done
else
  echo "Docker isn't running, so the Linux caches weren't looked at."
fi
