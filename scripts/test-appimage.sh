#!/usr/bin/env bash
# Open a built AppImage on each Ubuntu release we support, in throwaway containers (task #235).
#
# The Linux gate runs on the build image, so it can't see a package that needs a newer system or
# clashes with the user's own libraries. Both have happened: every AppImage before the 0.9.0
# rebuild failed on Ubuntu 24.04, and an early rebuild crashed at the first key press on 26.04.
# Another made the system's own tools load our libraries, which broke opening links.
#
# On each release this starts the app on X11 and on Wayland, steps through a photo, a HEIC, a PDF
# and a movie with the keyboard, listens for the movie's sound, opens the file dialog, starts a system program the way Blaze does, and
# quits. release-linux-docker.sh runs it.
#
# Usage: scripts/test-appimage.sh amd64|arm64 [AppImage]
set -euo pipefail
cd "$(dirname "$0")/.."
ARCH="${1:?usage: test-appimage.sh amd64|arm64 [AppImage]}"
case "$ARCH" in amd64) CPU=x86_64 ;; arm64) CPU=aarch64 ;; *) echo "unknown arch: $ARCH" >&2; exit 2 ;; esac
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' crates/blaze-app/Cargo.toml | head -1)"
IMAGE="${2:-dist/BlazeViewer-$VERSION-$CPU.AppImage}"
[[ -f "$IMAGE" ]] || { echo "error: $IMAGE not found" >&2; exit 1; }
ENGINE="${DOCKER:-docker}"
RELEASES=(22.04 24.04 26.04)
FIXTURES=crates/blaze-decode/tests/fixtures
OUT="$(mktemp -d)"
trap 'rm -rf "$OUT"' EXIT

cat > "$OUT/inside.sh" <<'INSIDE'
set -u
fail() { echo "FAIL $1"; tail -5 "/tmp/$MODE.log"; exit 1; }
title() { xdotool getwindowname "$(xdotool getwindowfocus)" 2>/dev/null; }
MODE=setup; . /etc/os-release
gtk=libgtk-3-0; [ "$VERSION_ID" = 22.04 ] || gtk=libgtk-3-0t64
export DEBIAN_FRONTEND=noninteractive
{ apt-get update && apt-get install -y xvfb xdotool openbox weston mesa-vulkan-drivers \
	libgl1-mesa-dri libegl1 $gtk libxkbcommon-x11-0 adwaita-icon-theme fonts-dejavu-core \
	libglib2.0-bin pulseaudio pulseaudio-utils; } \
	>/tmp/setup.log 2>&1 || fail "installing the test desktop"
mkdir /w; cp /in/a.jpg /in/b.heic /in/c.pdf /in/d.mkv /w; cp /in/app /w/app; chmod +x /w/app; cd /w
export APPIMAGE_EXTRACT_AND_RUN=1 PB_UPDATE_FEED=http://localhost:1
printf '#!/bin/sh\nout="$(gio version 2>&1)" && echo ok >/tmp/reveal || echo "$out" >/tmp/reveal\n' > /usr/local/bin/xdg-open
chmod +x /usr/local/bin/xdg-open
# Not a function key: xdotool's F9 doesn't reach the app on 26.04, though the real key does.
export XDG_CONFIG_HOME=/w/config
for dir in BlazeViewer blazeviewer; do mkdir -p "$XDG_CONFIG_HOME/$dir"; printf '[keys]\nreveal = ["J"]\n' > "$XDG_CONFIG_HOME/$dir/keymap.toml"; done
n=60
for MODE in x11 wayland; do
	n=$((n + 1)); export DISPLAY=:$n XDG_RUNTIME_DIR=/tmp/run-$MODE; mkdir -m700 "$XDG_RUNTIME_DIR"
	Xvfb "$DISPLAY" -screen 0 1280x800x24 >/dev/null 2>&1 & sleep 1
	pulseaudio -n --exit-idle-time=-1 --daemonize=yes -L module-native-protocol-unix \
		-L 'module-null-sink sink_name=speakers' 2>/dev/null
	run=(./app /w/a.jpg)
	if [ $MODE = x11 ]; then openbox >/dev/null 2>&1 &
	else
		weston --backend=x11-backend.so --socket=wl-test --idle-time=0 --shell=kiosk-shell.so >/dev/null 2>&1 &
		sleep 3; run=(env -u DISPLAY WAYLAND_DISPLAY=wl-test "${run[@]}")
	fi
	"${run[@]}" >/tmp/$MODE.log 2>&1 & app=$!
	# The app logs its (refused) update check soon after the window opens.
	for _ in $(seq 60); do grep -q 'update check skipped' /tmp/$MODE.log && break; kill -0 $app 2>/dev/null || fail "$MODE: didn't start"; sleep 1; done
	sleep 4
	[ $MODE = wayland ] && { xdotool mousemove 600 400 click 1; sleep 1; }
	for want in a.jpg b.heic c.pdf d.mkv; do
		kill -0 $app 2>/dev/null || fail "$MODE: stopped before $want"
		if [ $MODE = x11 ]; then case "$(title)" in "$want"*) ;; *) fail "$MODE: expected $want, got '$(title)'" ;; esac; fi
		[ $want = d.mkv ] || { xdotool key space; sleep 3; }
	done
	# The movie's sound has to reach the speakers, here a stand-in that records them.
	xdotool key p; sleep 3
	timeout 2 parec -d speakers.monitor --raw --format=s16le >/tmp/$MODE.pcm 2>/dev/null
	tr -d '\0' </tmp/$MODE.pcm | head -c 1000 | wc -c | grep -qx 1000 || fail "$MODE: the movie has no sound"
	xdotool key p; sleep 1
	# Show in File Manager runs xdg-open, which here is a stand-in that needs the system's gio.
	rm -f /tmp/reveal; xdotool key j; for _ in $(seq 10); do [ -s /tmp/reveal ] && break; sleep 1; done
	[ "$(cat /tmp/reveal 2>/dev/null)" = ok ] || fail "$MODE: system programs don't work from Blaze: $(cat /tmp/reveal 2>/dev/null)"
	grep -q 'decode failed' /tmp/$MODE.log && fail "$MODE: a file didn't decode"
	if [ $MODE = x11 ]; then
		xdotool key o; sleep 4; xdotool search --onlyvisible --name 'Open' >/dev/null 2>&1 || fail "$MODE: no Open dialog"
		xdotool key Escape; sleep 1
	fi
	kill -0 $app 2>/dev/null || fail "$MODE: stopped early"
	xdotool key Escape; for _ in $(seq 15); do kill -0 $app 2>/dev/null || break; sleep 1; done
	kill -0 $app 2>/dev/null && fail "$MODE: didn't quit"
	code=0; wait $app || code=$?
	# On Wayland the app has always exited with 127 after closing normally. Anything else is a crash.
	[ $code = 0 ] || { [ $MODE = wayland ] && [ $code = 127 ]; } || fail "$MODE: exit status $code"
done
echo "PASS Ubuntu $VERSION_ID: $(./app --version 2>/dev/null | tail -1)"
INSIDE
cp "$IMAGE" "$OUT/app"
cp "$FIXTURES/still-8bit.heic" "$OUT/b.heic"
cp crates/blaze-app-core/tests/fixtures/orient6.jpg "$OUT/a.jpg"
cp "$FIXTURES/video/longgop.mkv" "$OUT/d.mkv"
printf '%%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 300 400]>>endobj\ntrailer<</Root 1 0 R>>\n' > "$OUT/c.pdf"

echo ">> $(basename "$IMAGE") on Ubuntu ${RELEASES[*]} ($ARCH)"
pids=()
for r in "${RELEASES[@]}"; do
	"$ENGINE" run --rm --platform "linux/$ARCH" -v "$OUT:/in:ro" "ubuntu:$r" bash /in/inside.sh > "$OUT/$r.txt" 2>&1 &
	pids+=($!)
done
status=0
for i in "${!pids[@]}"; do
	wait "${pids[$i]}" || { status=1; echo "Ubuntu ${RELEASES[$i]}:"; }
	grep -A5 -E '^(PASS|FAIL)' "$OUT/${RELEASES[$i]}.txt" || { status=1; tail -5 "$OUT/${RELEASES[$i]}.txt"; }
done
exit $status
