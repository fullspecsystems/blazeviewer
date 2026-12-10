#!/usr/bin/env bash
# Task #172 Phase 0: drive the spike inside the Parallels VM from the host. Nothing is installed in
# the VM: every command goes through Parallels Tools (`prlctl exec`). prlctl re-splits arguments
# through a shell, so commands travel as scripts on stdin, never as quoted arguments.
#
#   vm.sh push              copy target/qlspike/QL Spike.app to the VM's /Applications, register it
#   vm.sh files             create the test files in ~/qlspike (synthetic, unique names)
#   vm.sh preview NAME      qlmanage -p ~/qlspike/NAME (a Quick Look window in the VM)
#   vm.sh close             quit any qlmanage
#   vm.sh shot OUT.png      screenshot the VM's display
#   vm.sh log [MINUTES]     the spike's log lines (subsystem ca.fullspec.qlspike)
#   vm.sh qllog [MINUTES]   Quick Look's own log lines (to see which provider ran, and errors)
#   vm.sh status            pluginkit's view of the extension
#   vm.sh guest  < script   run a script as the logged-in user;  vm.sh root < script: as root
set -euo pipefail

VM="${QLSPIKE_VM:-macOS 15}"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../.." && pwd)"
APP_DIR="$REPO/target/qlspike"

as_root() { prlctl exec "$VM" /bin/bash -s; }
# qlmanage is the opposite: it aborts (SIGABRT) under `launchctl asuser` + sudo, but opens its
# window fine from a plain `--current-user` exec. So GUI commands use this one.
as_gui() { prlctl exec "$VM" --current-user /bin/bash -s; }
# `prlctl exec --current-user` runs outside the user's login session, so XPC services (pkd for
# pluginkit, Spotlight, Quick Look) answer "Connection invalid". Run as root and step into the
# console user's session with `launchctl asuser`, then become that user.
as_user() {
	local script
	script="$(cat)"
	as_root <<EOF
U=\$(stat -f %u /dev/console); N=\$(stat -f %Su /dev/console)
T=\$(mktemp /tmp/qlspike.XXXXXX)
cat > "\$T" <<'INNER'
$script
INNER
chmod 755 "\$T"
launchctl asuser "\$U" sudo -H -u "\$N" /bin/bash "\$T"; rc=\$?
rm -f "\$T"; exit \$rc
EOF
}

cmd="${1:-}"
shift || true
case "$cmd" in
	push)
		as_root <<'EOF'
rm -rf "/Applications/QL Spike.app"
EOF
		tar -C "$APP_DIR" -cf - "QL Spike.app" | prlctl exec "$VM" /usr/bin/tar -C /Applications -xf -
		as_user <<'EOF'
LSREG=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
"$LSREG" -f "/Applications/QL Spike.app"
pluginkit -a "/Applications/QL Spike.app/Contents/PlugIns/QLSpikePreview.appex"
# Until the container app has run once, LaunchServices marks it launch-disabled and pkd
# keeps the extension inactive (Quick Look then shows its generic card).
open -g "/Applications/QL Spike.app"
sleep 3
pluginkit -m -A -D -v -i ca.fullspec.qlspike.preview
qlmanage -r >/dev/null 2>&1
EOF
		;;
	files)
		as_user <<'EOF'
D="$HOME/qlspike"; mkdir -p "$D"; cd "$D"
# Content is irrelevant to the placeholder (it draws its pattern for anything); the unique token
# in each name is what a privacy search looks for.
printf 'not really a dwg\n'  > qlspike-zq7w4-drawing.dwg
printf '0\nSECTION\n0\nEOF\n' > qlspike-zq7w4-drawing.dxf
printf 'PK not really\n'     > qlspike-zq7w4-model.3mf
printf 'ISO-10303-21;\n'     > qlspike-zq7w4-part.step
printf 'ISO-10303-21;\n'     > qlspike-zq7w4-part.stp
printf 'QLSPIKE:ALLOC\n'     > qlspike-alloc.dwg
printf 'QLSPIKE:SLEEP\n'     > qlspike-sleep.dwg
printf 'QLSPIKE:CORE\n'      > qlspike-core.dwg
ls -l
for f in *; do printf '%s  ' "$f"; mdls -raw -name kMDItemContentType "$f"; echo; done
EOF
		;;
	preview)
		name="$1"
		[[ "$name" =~ ^[A-Za-z0-9._/-]+$ && "$name" != *..* ]] || { echo "plain relative paths only" >&2; exit 2; }
		# The one form that works (2026-12-09): qlmanage launched directly (no bash wrapper, no
		# `sudo -H`) inside the console user's session. A plain `--current-user` exec can't reach
		# the per-user Quick Look services (it falls back to a generic card), and the wrapped/-H
		# form throws in -[QLPreviewView backingScaleFactor] (no screens visible).
		as_root <<EOF
pkill -9 -x qlmanage 2>/dev/null || true
U=\$(stat -f %u /dev/console); N=\$(stat -f %Su /dev/console)
( launchctl asuser "\$U" sudo -u "\$N" /usr/bin/qlmanage -p "/Users/\$N/qlspike/$name" </dev/null >/dev/null 2>&1 & )
sleep 1
echo "qlmanage pid \$(pgrep -x qlmanage)"
EOF
		;;
	close)
		as_root <<'EOF'
pkill -9 -x qlmanage 2>/dev/null || true
EOF
		;;
	shot)
		prlctl capture "$VM" --file "$1" >/dev/null && echo "$1"
		;;
	log)
		mins="${1:-5}"
		as_root <<EOF
log show --last ${mins}m --style compact --predicate 'subsystem == "ca.fullspec.qlspike"' > /tmp/qlspike-log.txt 2>&1
grep -v '^Timestamp' /tmp/qlspike-log.txt | cut -c 24- | tail -60
EOF
		;;
	qllog)
		mins="${1:-5}"
		as_root <<EOF
log show --last ${mins}m --style compact --predicate '(subsystem BEGINSWITH "com.apple.quicklook" OR process == "QuickLookUIService" OR process == "qlmanage" OR process == "QLSpikePreview" OR (process == "pkd" AND eventMessage CONTAINS "qlspike")) AND messageType >= 0' > /tmp/qlspike-qllog.txt 2>&1
grep -v '^Timestamp' /tmp/qlspike-qllog.txt | cut -c 24- | tail -80
EOF
		;;
	status)
		as_user <<'EOF'
pluginkit -m -A -D -v -i ca.fullspec.qlspike.preview
pluginkit -m -v -p com.apple.quicklook.preview | grep -iE "qlspike|SceneKit"
EOF
		;;
	guest) as_user ;;
	root) as_root ;;
	*) sed -n '2,16p' "$0"; exit 2 ;;
esac
