#!/bin/bash
# Start a copy of the Mac app several times with given settings, and count how often it dies.
#
#   scripts/mac-launch-check.sh [-n TIMES] [-w SECONDS] [-b] [-i IDENTIFIER] [-s 'settings line']... "path/to/Blaze Viewer.app" [FILE]
#
#   -n  how many launches (default 10)
#   -w  how long each one may take to die (default 4 seconds)
#   -b  open it in the background (`open -g`), as it is when something else is in front
#   -i  the copy's bundle identifier (default ca.fullspec.BlazeViewer.launchcheck)
#   -s  a line for the copy's settings.toml, such as  -s 'fullscreen = true'. Repeat for more.
#
# Without -s it runs the three that matter for a release: a new Mac's settings, a start into full screen that
# was remembered, and "Start in: Full screen". A start into full screen could crash every time in 0.10.0 to 0.11.0.
#
# It never touches the installed app, its settings or its windows: it works on a copy with another identity, with a
# throwaway home folder, muted, without the Quick Look extension, and takes the copy off the system's list afterwards.
# A launch counts as dead when the process is gone, and crash reports that name the copy are counted as well.
# Exit status: 0 when every launch survived.
#
# Zero deaths prove less than they seem to. macOS keeps window state for each bundle identifier, outside the home
# folder, and it decides how the first window is made: by AppKit as the app starts, or a moment later by Blaze itself
# (`openViewerIfMissing`), when macOS remembers the app as having had no window. The full screen crash only happened
# the second way, so one identifier died every time and a new one never did, with the same app. An identifier that
# has shown a crash is worth keeping: pass it with -i to see the same crash again, and to see it gone.
set -u

times=10 wait=4 background= file= identifier=ca.fullspec.BlazeViewer.launchcheck
lines=()
while getopts "n:w:bi:s:" opt; do
	case "$opt" in
		n) times=$OPTARG ;;
		w) wait=$OPTARG ;;
		b) background=-g ;;
		i) identifier=$OPTARG ;;
		s) lines+=("$OPTARG") ;;
		*) sed -n '2,17p' "$0" >&2; exit 2 ;;
	esac
done
shift $((OPTIND - 1))
app=${1:-}
file=${2:-}
[ -d "$app" ] || { echo "usage: $0 [-n TIMES] [-w SECONDS] [-b] [-i IDENTIFIER] [-s 'line']... APP [FILE]" >&2; exit 2; }

work=$(mktemp -d) || exit 1
work=$(cd "$work" && pwd -P)
copy="$work/Blaze Launch Check.app"
binary="$copy/Contents/MacOS/Blaze Viewer"
reports="$HOME/Library/Logs/DiagnosticReports"
lsregister=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister

cleanup() {
	pkill -9 -f "$binary" 2>/dev/null
	"$lsregister" -u "$copy" 2>/dev/null
	rm -rf "${work:?}"
}
trap cleanup EXIT

cp -R "$app" "$copy" || exit 1
rm -rf "$copy/Contents/PlugIns"
/usr/libexec/PlistBuddy -c "Set :CFBundleIdentifier $identifier" "$copy/Contents/Info.plist" || exit 1
/usr/libexec/PlistBuddy -c "Delete :SUFeedURL" "$copy/Contents/Info.plist" 2>/dev/null
codesign --force --deep -s - "$copy" 2>/dev/null || { echo "could not sign the copy" >&2; exit 1; }

# The copy's own reports: its path is in each.
crashes() { grep -l "Blaze Launch Check.app" "$reports"/Blaze\ Viewer-*.ips 2>/dev/null | wc -l | tr -d ' '; }

# run "settings…" (lines separated by newlines, may be empty)
failed=0
run() {
	local settings=$1 label=$2 home="${work:?}/home" dead=0 before i pid
	rm -rf "$home"
	mkdir -p "$home/Library/Application Support/BlazeViewer"
	[ -n "$settings" ] && printf '%s\n' "$settings" > "$home/Library/Application Support/BlazeViewer/settings.toml"
	before=$(crashes)
	for i in $(seq "$times"); do
		# shellcheck disable=SC2086
		open -n $background -a "$copy" --env HOME="$home" --env CFFIXED_USER_HOME="$home" --args --mute ${file:+"$file"}
		sleep "$wait"
		pid=$(pgrep -f "$binary" | head -1)
		if [ -z "$pid" ]; then dead=$((dead + 1)); else kill -9 "$pid" 2>/dev/null; fi
		sleep 0.5
	done
	sleep 2 # reports take a moment
	echo "$label: died in $dead of $times launches, $(( $(crashes) - before )) crash reports"
	[ "$dead" -eq 0 ] || failed=1
}

if [ ${#lines[@]} -gt 0 ]; then
	settings=$(printf '%s\n' "${lines[@]}")
	run "$settings" "$(printf '%s' "$settings" | tr '\n' ';')"
else
	run "" "a new Mac's settings"
	run "fullscreen = true" "full screen remembered (fullscreen = true)"
	run 'startup_mode = "fullscreen"' 'Start in: Full screen (startup_mode = "fullscreen")'
fi
exit $failed
