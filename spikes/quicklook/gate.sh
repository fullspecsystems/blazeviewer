#!/usr/bin/env bash
# Task #172 Phase 0.1: the privacy gate, run in the disposable VM (quicklook-plan.md §4.6).
#
#   spikes/quicklook/gate.sh                 prepare, run A (extension disabled), run B (enabled)
#   GATE_RUNS=C spikes/quicklook/gate.sh     run C: enabled, MALFORMED files through the real readers
#                                            (a STEP with a rejected record, garbage DWG and 3MF), each
#                                            carrying the token in its name AND its content
#
# Two runs over the same Finder surfaces, each on its own files tagged with a unique token, so
# anything that appears in run B (extension enabled, token B) and has no counterpart in run A
# (extension disabled, token A) is attributable to the extension:
#   Space in Finder (open + close) · column view's preview pane · gallery view · Get Info
# Evidence per run, all collected inside the VM and copied to target/qlspike-gate/:
#   fs_usage -w -f filesys over the whole run (every process), its write-type operations
#   every file under the data-volume roots changed since the run's marker (catches in-place DB/WAL
#     changes that a directory listing misses)
#   which of those files contain the run's token; the token in the unified log for the run
#   the Quick Look thumbnail cache (files, sizes, row counts) after each run
#   the extension's own container
# Spotlight's preview is not covered (it needs ⌘-Space; no reliable modifier keys via prlctl).
set -euo pipefail

VM="${QLSPIKE_VM:-macOS 15}"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../.." && pwd)"
OUT="$REPO/target/qlspike-gate"
TOKA="pgA7m3x"
TOKB="pgB4n8q"
TOKC="pgC5r1t"
RUNS="${GATE_RUNS:-AB}"
EXT_ID="ca.fullspec.qlspike.preview"
SPACE=57

root() { prlctl exec "$VM" /bin/bash -s; }
key() { prlctl send-key-event "$VM" --scancode "$1" >/dev/null; }
# Run an AppleScript as the console user, inside their session (Finder automation was allowed
# once, interactively, in this VM's snapshot).
finder() {
	root <<EOF
launchctl asuser 501 sudo -u test /usr/bin/osascript <<'AS'
tell application "Finder"
$1
end tell
AS
EOF
}
fetch() { printf 'cat %q\n' "$1" | root > "$2"; }

mkdir -p "$OUT"

echo "==> prepare: files for runs $RUNS, then let Spotlight and Finder settle"
root <<EOF
for t in $TOKA $TOKB; do
	case "$RUNS" in *A*|*B*) ;; *) continue ;; esac
	d=/Users/test/qlspike/gate-\$t
	sudo -u test mkdir -p "\$d"
	sudo -u test sh -c "printf 'synthetic dwg\n' > '\$d/\$t-drawing.dwg'; printf 'synthetic 3mf\n' > '\$d/\$t-model.3mf'"
done
case "$RUNS" in *C*)
	d=/Users/test/qlspike/gate-$TOKC
	sudo -u test mkdir -p "\$d"
	# A real STEP part with one record the reader refuses (and reports on stderr), the token in it.
	sed "s/^DATA;/DATA;\\
#9999=CARTESIAN_POINT('$TOKC-in-content',('bad'));/" /Users/test/qlspike/qltest/box.step > "\$d/$TOKC-part.step"
	{ printf 'AC1032$TOKC-in-content'; head -c 4096 /dev/urandom; } > "\$d/$TOKC-drawing.dwg"
	{ printf 'PK\003\004$TOKC-in-content'; head -c 4096 /dev/urandom; } > "\$d/$TOKC-model.3mf"
	chown -R test:staff "\$d"
	grep -c "$TOKC-in-content" "\$d/$TOKC-part.step"
	;;
esac
C=\$(sudo -u test getconf DARWIN_USER_CACHE_DIR)
echo "user cache dir: \$C"
EOF
sleep 30

run() {
	local tok="$1" election="$2" label="$3"
	shift 3
	local files=("$@")
	local dir="/Users/test/qlspike/gate-$tok"
	echo "==> run $label: extension $election, token $tok"
	root <<EOF
launchctl asuser 501 sudo -u test pluginkit -e $election -i $EXT_ID
pkill -9 -f QLSpikePreview 2>/dev/null; pkill -f QuickLookUIService 2>/dev/null; sleep 2
date +"%Y-%m-%d %H:%M:%S" > /tmp/gate-$label.start
touch /tmp/gate-$label.mark; sleep 1
( fs_usage -w -f filesys > /tmp/fsu-$label.txt 2>&1 & echo \$! > /tmp/fsu-$label.pid )
sleep 2
EOF
	ref() { printf '((POSIX file "%s/%s") as alias)' "$dir" "$1"; }
	# 1. Space (open, then close) on each file, icon view.
	finder "activate
set w to make new Finder window to (POSIX file \"$dir\" as alias)
set current view of w to icon view"
	for f in "${files[@]}"; do
		finder "activate
select $(ref "$f")"
		sleep 2; key $SPACE; sleep 4; key $SPACE; sleep 2
	done
	# 2. Column view's preview pane.
	finder "activate
set current view of front Finder window to column view"
	for f in "${files[@]}"; do finder "select $(ref "$f")"; sleep 5; done
	# 3. Gallery view.
	finder "set current view of front Finder window to flow view"
	for f in "${files[@]}"; do finder "select $(ref "$f")"; sleep 5; done
	# 4. Get Info.
	for f in "${files[@]}"; do
		finder "open information window of $(ref "$f")"
		sleep 5
		finder "close information window of $(ref "$f")"
	done
	finder "set current view of front Finder window to icon view
close front Finder window"
	echo "    surfaces done; letting processes settle and exit"
	sleep 30
	root <<EOF
kill \$(cat /tmp/fsu-$label.pid) 2>/dev/null; sleep 1
# Every file changed since the marker, on the data-volume roots (in-place DB/WAL changes included).
find /Users/test /private/var/folders /Library /private/var/db /private/tmp /Users/Shared -xdev -type f -newer /tmp/gate-$label.mark 2>/dev/null \
	| grep -vE '^/private/tmp/(fsu-|gate-|qlspike)|^/private/var/db/diagnostics|^/private/var/db/uuidtext' > /tmp/changed-$label.txt || true
wc -l < /tmp/changed-$label.txt
# Files among those that contain this run's token.
: > /tmp/token-$label.txt
while IFS= read -r f; do grep -l -a -F "$tok" "\$f" >> /tmp/token-$label.txt 2>/dev/null || true; done < /tmp/changed-$label.txt
# Write-type operations from the trace, as "process  call  path".
grep -E '(WrData|WrMeta| write | pwrite|writev|rename|unlink|mkdir|ftruncate|fsync|open +F=[0-9]+ +\([^)]*[WC])' /tmp/fsu-$label.txt \
	| grep -vE 'fs_usage|/private/tmp/(fsu-|gate-|qlspike)' > /tmp/writes-$label.txt || true
# The token in the unified log for this run (redacted paths would not match).
log show --start "\$(cat /tmp/gate-$label.start)" --style compact 2>/dev/null > /tmp/gatelog-$label.txt
{ grep -c -F "$tok" /tmp/gatelog-$label.txt; grep -c -F "$tok-in-content" /tmp/gatelog-$label.txt; } | tr '\n' ' ' > /tmp/logtoken-$label.txt || true
: > /tmp/contenttoken-$label.txt
while IFS= read -r f; do grep -l -a -F "$tok-in-content" "\$f" >> /tmp/contenttoken-$label.txt 2>/dev/null || true; done < /tmp/changed-$label.txt
# The thumbnail cache and the extension's container after the run.
C=\$(sudo -u test getconf DARWIN_USER_CACHE_DIR)
{ for d in "\$C"com.apple.QuickLook.thumbnailcache "\$C"com.apple.quicklook.ThumbnailsAgent; do
	[ -d "\$d" ] && find "\$d" -type f -exec ls -lT {} \; ; done
  for db in \$(find "\$C" -path '*thumbnailcache*' -name '*.sqlite' 2>/dev/null); do
	echo "== \$db"; sqlite3 "\$db" "select name from sqlite_master where type='table';" 2>&1
	for t in \$(sqlite3 "\$db" "select name from sqlite_master where type='table';" 2>/dev/null); do
		echo "\$t: \$(sqlite3 "\$db" "select count(*) from \$t;" 2>&1)"; done; done
  echo "== extension container"; find /Users/test/Library/Containers/$EXT_ID -type f 2>/dev/null -exec ls -lT {} \;
} > /tmp/cache-$label.txt 2>&1
EOF
	for f in changed token contenttoken writes logtoken cache; do fetch "/tmp/$f-$label.txt" "$OUT/$f-$label.txt"; done
	echo "    run $label: $(wc -l < "$OUT/changed-$label.txt") files changed, $(wc -l < "$OUT/token-$label.txt") contain $tok ($(wc -l < "$OUT/contenttoken-$label.txt") its in-content marker), log mentions (token, in-content): $(cat "$OUT/logtoken-$label.txt")"
}

case "$RUNS" in *A*) run "$TOKA" ignore A "$TOKA-drawing.dwg" "$TOKA-model.3mf" ;; esac
case "$RUNS" in *B*) run "$TOKB" use B "$TOKB-drawing.dwg" "$TOKB-model.3mf" ;; esac
case "$RUNS" in *C*) run "$TOKC" use C "$TOKC-part.step" "$TOKC-drawing.dwg" "$TOKC-model.3mf" ;; esac
LAST="${RUNS: -1}"

echo "==> spike log for run $LAST (requests our extension served)"
root <<EOF > "$OUT/spike-log-$LAST.txt"
log show --start "\$(cat /tmp/gate-$LAST.start)" --style compact --predicate 'subsystem == "ca.fullspec.qlspike"' 2>/dev/null | grep -v '^Timestamp' | cut -c 24-
EOF
echo "    extension requests in run $LAST: $(grep -cE 'request [0-9]+: [0-9.]+ s after' "$OUT/spike-log-$LAST.txt"), drawn: $(grep -c 'drawn' "$OUT/spike-log-$LAST.txt")"
echo "==> results in $OUT"
