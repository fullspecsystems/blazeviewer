#!/usr/bin/env bash
# Task #172: the Quick Look privacy gate for Blaze Viewer's real extension, in the disposable VM
# (quicklook-plan.md §4.6; the Phase 0 spike's gate, spikes/quicklook/gate.sh, generalized).
#
#   scripts/quicklook-gate.sh push    install the built app ("target/swift-host/release/Blaze
#                                     Viewer.app", which must be a --bundle-ffmpeg build: the VM
#                                     has no Homebrew) into the VM's /Applications, register it,
#                                     run it once, and remove the Phase 0 spike if it is there
#   scripts/quicklook-gate.sh run     copy the corpus's privacy files (scripts/ql-corpus.sh) into
#                                     the VM and run the gate: A, the extension disabled, on copies
#                                     renamed with a baseline token; D, enabled, on the originals
#                                     (GATE_RUNS=A or D for one; GATE_SKIP_FILES=1 keeps the files)
#
# The corpus files carry a name token (pgQ7corpus) and, where the format holds text, a content
# token (the corpus README explains it); the content token is built from two halves here too.
# Each run drives every Finder surface (Space, column view's preview pane, Gallery, Get Info) and
# collects, inside the VM: an all-process fs_usage write trace, every file changed since the run
# began, which of those hold the run's tokens, the token in the unified log, the Quick Look
# thumbnail cache and the extension's container. Results land in target/quicklook-gate/.
# Never against the owner's own account: the VM only (snapshot before, switch back after).
set -euo pipefail

VM="${QLGATE_VM:-macOS 15}"
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="$REPO/target/quicklook-gate"
APP="$REPO/target/swift-host/release/Blaze Viewer.app"
CORPUS="$REPO/target/ql-corpus/privacy"
EXT_ID="ca.fullspec.BlazeViewer.QuickLook"
# The extension for music (task #303). It logs nothing, so the trace shows whether it ran.
MUSIC_ID="ca.fullspec.BlazeViewer.QuickLookMusic"
NTOK="pgQ7corpus"
BTOK="pgQ7basel"
CTOK="pgQ7""content"
SPACE=57
# One file per new path through the extension: .scad source, video pages (poster + facts),
# comics, the new rasters, and a drawing.
FILES="scad-$NTOK.scad mkv-$NTOK.mkv webm-$NTOK.webm avi-$NTOK.avi wmv-$NTOK.wmv cbz-$NTOK.cbz cbr-$NTOK.cbr qoi-$NTOK.qoi pam-$NTOK.pam pnm-$NTOK.pnm ff-$NTOK.ff dxf-$NTOK.dxf"
# Silent, because they play by themselves.
MUSIC="mod-$NTOK.mod mka-$NTOK.mka"

root() { prlctl exec "$VM" /bin/bash -s; }
# prlctl fails now and then with "PrlJob_GetRetCode: Invalid argument"; a key press is retried.
key() {
	local i
	for i in 1 2 3; do
		prlctl send-key-event "$VM" --scancode "$1" >/dev/null 2>&1 && return 0
		sleep 1
	done
	echo "error: key $1 not sent; the gate can't vouch for this run" >&2
	exit 1
}
finder() {
	local i
	for i in 1 2 3; do finder_once "$1" && return 0; sleep 1; done
	echo "error: Finder step failed: $1" >&2
	exit 1
}
finder_once() {
	root <<EOF
launchctl asuser 501 sudo -u test /usr/bin/osascript <<'AS'
tell application "Finder"
$1
end tell
AS
EOF
}
fetch() {
	local i
	for i in 1 2 3; do printf 'cat %q\n' "$1" | root > "$2" 2>/dev/null && return 0; sleep 2; done
	echo "error: could not fetch $1 from the VM" >&2
	exit 1
}

push() {
	local one
	for one in BlazeQuickLook BlazeQuickLookMusic; do
		[[ -d "$APP/Contents/PlugIns/$one.appex" ]] || { echo "error: no $one in $APP" >&2; exit 1; }
	done
	if otool -L "$APP/Contents/Frameworks/libblaze_mac_ffi.dylib" | grep -q /opt/homebrew; then
		echo "error: $APP links Homebrew FFmpeg; build it with --bundle-ffmpeg for the VM" >&2
		exit 1
	fi
	root <<'EOF'
LSREG=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
if [ -d "/Applications/QL Spike.app" ]; then
	launchctl asuser 501 sudo -u test pluginkit -r "/Applications/QL Spike.app/Contents/PlugIns/QLSpikePreview.appex" 2>/dev/null || true
	launchctl asuser 501 sudo -u test "$LSREG" -u "/Applications/QL Spike.app" 2>/dev/null || true
	rm -rf "/Applications/QL Spike.app"
fi
rm -rf "/Applications/Blaze Viewer.app"
EOF
	tar -C "$(dirname "$APP")" -cf - "Blaze Viewer.app" | prlctl exec "$VM" /usr/bin/tar -C /Applications -xf -
	root <<EOF
LSREG=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
launchctl asuser 501 sudo -u test "\$LSREG" -f "/Applications/Blaze Viewer.app"
for one in BlazeQuickLook BlazeQuickLookMusic; do
	launchctl asuser 501 sudo -u test pluginkit -a "/Applications/Blaze Viewer.app/Contents/PlugIns/\$one.appex"
done
# Until the app has run once, macOS keeps its extension off.
launchctl asuser 501 sudo -u test open -g "/Applications/Blaze Viewer.app"
sleep 6
launchctl asuser 501 sudo -u test osascript -e 'quit app id "ca.fullspec.BlazeViewer"' 2>/dev/null || true
launchctl asuser 501 sudo -u test pluginkit -m -A -D -v -i $EXT_ID
launchctl asuser 501 sudo -u test pluginkit -m -A -D -v -i $MUSIC_ID
launchctl asuser 501 sudo -u test qlmanage -r >/dev/null 2>&1 || true
EOF
}

files() {
	local f
	for f in $FILES $MUSIC; do [[ -f "$CORPUS/$f" ]] || { echo "error: $CORPUS/$f missing; run scripts/ql-corpus.sh" >&2; exit 1; }; done
	# shellcheck disable=SC2086
	# prlctl re-splits a `bash -c` command line, so the folder is made by a script on stdin and
	# the files arrive through a bare tar.
	printf 'rm -rf /tmp/qlgate-in\nmkdir -p /tmp/qlgate-in\n' | root
	# prlctl drops a transfer now and then ("PrlJob_GetResult", then "tar: Write error"); a copy
	# is safe to repeat.
	local i
	for i in 1 2 3; do
		tar -C "$CORPUS" -cf - $FILES $MUSIC | prlctl exec "$VM" /usr/bin/tar -C /tmp/qlgate-in -xf - && break
		if (( i == 3 )); then echo "error: the corpus files could not be copied into the VM" >&2; exit 1; fi
		sleep 3
	done
	root <<EOF
rm -rf /Users/test/qlgate
mkdir -p /Users/test/qlgate/A /Users/test/qlgate/D
for f in /tmp/qlgate-in/*; do
	b=\$(basename "\$f")
	cp "\$f" "/Users/test/qlgate/D/\$b"
	cp "\$f" "/Users/test/qlgate/A/\${b//$NTOK/$BTOK}"
done
chown -R test:staff /Users/test/qlgate
rm -rf /tmp/qlgate-in
ls /Users/test/qlgate/A /Users/test/qlgate/D | head -30
EOF
}

run() {
	local tok="$1" election="$2" label="$3"
	shift 3
	local files=("$@")
	local dir="/Users/test/qlgate/$label"
	echo "==> run $label: extension $election, token $tok"
	root <<EOF
launchctl asuser 501 sudo -u test pluginkit -e $election -i $EXT_ID
launchctl asuser 501 sudo -u test pluginkit -e $election -i $MUSIC_ID
pkill -9 -f BlazeQuickLook 2>/dev/null; pkill -f QuickLookUIService 2>/dev/null; sleep 2
date +"%Y-%m-%d %H:%M:%S" > /tmp/gate-$label.start
touch /tmp/gate-$label.mark; sleep 1
# A tracer left by an aborted run holds ktrace ("Resource busy") and keeps writing: stop it.
pkill -x fs_usage 2>/dev/null; sleep 1
rm -f /tmp/fsu-$label.txt /tmp/collect-$label.sh /tmp/collect-$label.out /tmp/collect-$label.done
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
	# The collection greps a trace that can pass 200 MB, which outlasts a prlctl exec: on the 0.7.0
	# run the host got "PrlJob_GetResult: Invalid argument" three times while the VM finished the
	# work. So it runs in the background in the VM, started once, and the host polls with short
	# execs.
	local i
	for i in 1 2 3; do
		root <<EOF && break
if [ ! -e /tmp/collect-$label.out ]; then
cat > /tmp/collect-$label.sh <<'COLLECT'
kill \$(cat /tmp/fsu-$label.pid) 2>/dev/null; sleep 1
if head -c 200 /tmp/fsu-$label.txt | grep -aq 'ktrace_start' || [ \$(wc -l < /tmp/fsu-$label.txt) -lt 1000 ]; then
	echo "FSU-FAILED"
fi
# Every file changed since the marker, on the data-volume roots (in-place DB/WAL changes included).
find /Users/test /private/var/folders /Library /private/var/db /private/tmp /Users/Shared -xdev -type f -newer /tmp/gate-$label.mark 2>/dev/null \
	| grep -vE '^/private/tmp/(fsu-|gate-|collect-|qlspike|qlgate)|^/private/var/db/diagnostics|^/private/var/db/uuidtext' > /tmp/changed-$label.txt || true
wc -l < /tmp/changed-$label.txt
# Files among those that contain this run's token.
: > /tmp/token-$label.txt
while IFS= read -r f; do grep -l -a -F "$tok" "\$f" >> /tmp/token-$label.txt 2>/dev/null || true; done < /tmp/changed-$label.txt
# Write-type operations from the trace, as "process  call  path".
grep -a -E '(WrData|WrMeta| write | pwrite|writev|rename|unlink|mkdir|ftruncate|fsync|open +F=[0-9]+ +\([^)]*[WC])' /tmp/fsu-$label.txt \
	| grep -vE 'fs_usage|/private/tmp/(fsu-|gate-|collect-|qlspike|qlgate)' > /tmp/writes-$label.txt || true
# Whether the extension for music ran. fs_usage cuts names at 16 letters.
grep -a -c BlazeQuickLookMu /tmp/fsu-$label.txt > /tmp/music-$label.txt || true
# The token in the unified log for this run (redacted paths would not match).
log show --info --debug --start "\$(cat /tmp/gate-$label.start)" --style compact 2>/dev/null > /tmp/gatelog-$label.txt
{ grep -c -F "$tok" /tmp/gatelog-$label.txt; grep -c -F "$CTOK" /tmp/gatelog-$label.txt; } | tr '\n' ' ' > /tmp/logtoken-$label.txt || true
: > /tmp/contenttoken-$label.txt
while IFS= read -r f; do grep -l -a -F "$CTOK" "\$f" >> /tmp/contenttoken-$label.txt 2>/dev/null || true; done < /tmp/changed-$label.txt
# The thumbnail cache and the extension's container after the run.
C=\$(sudo -u test getconf DARWIN_USER_CACHE_DIR)
{ for d in "\$C"com.apple.QuickLook.thumbnailcache "\$C"com.apple.quicklook.ThumbnailsAgent; do
	[ -d "\$d" ] && find "\$d" -type f -exec ls -lT {} \; ; done
  for db in \$(find "\$C" -path '*thumbnailcache*' -name '*.sqlite' 2>/dev/null); do
	echo "== \$db"; sqlite3 "\$db" "select name from sqlite_master where type='table';" 2>&1
	for t in \$(sqlite3 "\$db" "select name from sqlite_master where type='table';" 2>/dev/null); do
		echo "\$t: \$(sqlite3 "\$db" "select count(*) from \$t;" 2>&1)"; done; done
  echo "== extension container"; find /Users/test/Library/Containers/$EXT_ID /Users/test/Library/Containers/$MUSIC_ID -type f 2>/dev/null -exec ls -lT {} \;
} > /tmp/cache-$label.txt 2>&1
touch /tmp/collect-$label.done
COLLECT
# A subshell, as for fs_usage above: nohup refuses here ("can't detach from console").
( /bin/bash /tmp/collect-$label.sh > /tmp/collect-$label.out 2>&1 < /dev/null & )
fi
EOF
		if (( i == 3 )); then
			echo "error: run $label's results collection could not be started in the VM" >&2
			exit 1
		fi
		sleep 3
	done
	for i in $(seq 1 120); do
		sleep 5
		[[ "$(printf 'test -f /tmp/collect-%s.done && echo done\n' "$label" | root 2>/dev/null)" == done ]] && break
		if (( i == 120 )); then
			echo "error: run $label's results collection didn't finish in the VM within 10 minutes" >&2
			exit 1
		fi
	done
	fetch "/tmp/collect-$label.out" "$OUT/collect-$label.txt"
	if grep -q FSU-FAILED "$OUT/collect-$label.txt"; then
		echo "error: run $label's fs_usage trace is missing or empty; the gate can't vouch for it" >&2
		exit 1
	fi
	for f in changed token contenttoken writes logtoken cache music; do fetch "/tmp/$f-$label.txt" "$OUT/$f-$label.txt"; done
	echo "    run $label: $(wc -l < "$OUT/changed-$label.txt") files changed, $(wc -l < "$OUT/token-$label.txt") contain $tok ($(wc -l < "$OUT/contenttoken-$label.txt") its in-content marker), log mentions (token, in-content): $(cat "$OUT/logtoken-$label.txt")"
}


cmd="${1:-}"
case "$cmd" in
	push) push ;;
	run)
		mkdir -p "$OUT"
		RUNS="${GATE_RUNS:-AD}"
		if [[ "${GATE_SKIP_FILES:-0}" != 1 ]]; then
			files
			echo "==> letting Spotlight and Finder settle"
			sleep 30
		fi
		# shellcheck disable=SC2046
		case "$RUNS" in *A*) run "$BTOK" ignore A $(for f in $FILES $MUSIC; do echo "${f//$NTOK/$BTOK}"; done) ;; esac
		# The extension logs at debug level only, which macOS keeps nowhere by default: turn it
		# on for this subsystem, in the VM, for the run, so the gate can count what it served.
		root <<EOF
log config --subsystem $EXT_ID --mode "level:debug,persist:debug"
EOF
		# shellcheck disable=SC2086
		case "$RUNS" in *D*) run "$NTOK" use D $FILES $MUSIC ;; esac
		root <<EOF
log config --subsystem $EXT_ID --reset
EOF
		fail=0
		# One label per run: "AD" is two runs, so test each letter (the word "AD" names no files).
		for label in A D; do
			[[ "$RUNS" == *"$label"* ]] || continue
			for f in token contenttoken; do
				if [[ -s "$OUT/$f-$label.txt" ]]; then
					echo "FAIL: run $label: files holding the token ($f):" >&2
					cat "$OUT/$f-$label.txt" >&2
					fail=1
				fi
			done
			if [[ "$(tr -d ' \n' < "$OUT/logtoken-$label.txt")" != "00" ]]; then
				echo "FAIL: run $label: the token is in the unified log ($(cat "$OUT/logtoken-$label.txt"))" >&2
				fail=1
			fi
		done
		case "$RUNS" in *D*)
			echo "==> the extension's log for run D (results only: format and code)"
			root <<EOF > "$OUT/extension-log-D.txt"
log show --info --debug --start "\$(cat /tmp/gate-D.start)" --style compact --predicate 'subsystem == "$EXT_ID"' 2>/dev/null | grep -v '^Timestamp' | cut -c 24-
EOF
			renders=$(grep -c 'render' "$OUT/extension-log-D.txt" || true)
			ok=$(grep -c 'code 0' "$OUT/extension-log-D.txt" || true)
			echo "    renders in run D: $renders, ok: $ok"
			# Every file must have gone through the extension at least once (the .scad page is
			# drawn in Swift and logs nothing, so one fewer than the files).
			nfiles=$(echo $FILES | wc -w)
			if (( renders < nfiles - 1 || ok != renders )); then
				echo "FAIL: run D didn't exercise the extension on every file (renders $renders, ok $ok, files $nfiles)" >&2
				fail=1
			fi
			if (( $(tr -d ' \n' < "$OUT/music-D.txt") == 0 )); then
				echo "FAIL: run D didn't exercise the extension for music" >&2
				fail=1
			fi
			;;
		esac
		echo "==> results in $OUT"
		if (( fail )); then echo "==> GATE FAILED" >&2; exit 1; fi
		echo "==> gate passed"
		;;
	*) sed -n '2,20p' "$0"; exit 2 ;;
esac
