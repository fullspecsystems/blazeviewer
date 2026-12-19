#!/usr/bin/env python3
"""Play synthetic silent 23.976 fps MKVs in the release Mac app and measure A/V sync.

Run scripts/build-swift-host.sh --release first. Requires ffmpeg and Accessibility
for the test controls. No screenshots, audio recording or global key events.
Use --seconds 1800 to extend the steady-play portion of each run. This measures
the frame selected against the audio clock. Physical lip-sync, actual underruns
and network stalls still need separate verification.
"""
import argparse
import math
import os
from pathlib import Path
import re
import subprocess
import tempfile
import threading
import time

ROOT = Path(__file__).resolve().parents[2]
APP = ROOT / "target/swift-host/release/Blaze Viewer.app/Contents/MacOS/Blaze Viewer"
PREFIX = "[blaze-video] "
SAMPLE = re.compile(r"av_ms=([+-][0-9.]+).*sample_age_ms=(\d+)")


def analyze(lines, minimum):
    """A smoke alarm, not a perceptual threshold. Three bad polls span about 4 s."""
    events = []
    offsets = []
    streak = 0
    for line in lines:
        if not line.startswith(PREFIX):
            continue
        event = line[len(PREFIX):].split(" ", 1)[0]
        if event != "session":
            events.append(event)
            streak = 0
            continue
        match = SAMPLE.search(line)
        if not match or int(match[2]) > 750:
            streak = 0
            continue
        offset = float(match[1])
        offsets.append(abs(offset))
        streak = streak + 1 if abs(offset) >= 100 else 0
        if streak >= 3:
            raise ValueError(f"sustained A/V offset at sample {len(offsets)}, last {offset:+.1f} ms")
    if any(name not in events for name in ("pause", "resume")):
        raise ValueError("pause/resume missing")
    if events.count("seek") < 2 or events.count("seek-ack") != events.count("seek"):
        raise ValueError("missing seek or audio acknowledgement")
    if len(offsets) < minimum:
        raise ValueError(f"only {len(offsets)} fresh, paired samples, expected at least {minimum}")
    return offsets


def play(root, helper, codec, seconds):
    home = root / codec
    home.mkdir()
    movie = home / "timing.mkv"
    subprocess.run([
        "ffmpeg", "-nostdin", "-v", "error", "-f", "lavfi", "-i",
        "testsrc2=size=480x270:rate=24000/1001", "-f", "lavfi", "-i",
        "anullsrc=r=48000:cl=5.1", "-t", str(seconds + 10), "-pix_fmt", "yuv420p10le",
        "-c:v", "libx265", "-preset", "ultrafast", "-x265-params",
        "pools=4:keyint=48:log-level=error", "-c:a", codec, "-strict", "experimental", movie,
    ], check=True)
    lines = []
    env = dict(os.environ, HOME=str(home), CFFIXED_USER_HOME=str(home), PB_TRACE="1")
    with subprocess.Popen([APP, "--windowed", "--scale", "fit", movie], env=env,
                          stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
                          text=True, errors="replace") as app:
        def read():
            for line in app.stderr:
                if line.startswith(PREFIX) and ("av_ms=" in line or "sync=" in line):
                    lines.append(line)

        def command(control):
            if app.poll() is not None:
                raise RuntimeError("test window exited early")
            subprocess.run([helper, str(app.pid), control], check=True, timeout=10)

        reader = threading.Thread(target=read, daemon=True)
        reader.start()
        try:
            time.sleep(3)
            command("toggle")
            time.sleep(7)
            command("toggle")
            time.sleep(1.5)
            command("toggle")
            time.sleep(6)
            command("seek-right")
            time.sleep(6)
            command("seek-left")
            try:
                app.wait(timeout=seconds - 19)
            except subprocess.TimeoutExpired:
                pass  # The test app should still be playing.
            else:
                raise RuntimeError("test window exited early")
        finally:
            if app.poll() is None:
                app.terminate()
                try:
                    app.wait(timeout=4)
                except subprocess.TimeoutExpired:
                    app.kill()
                    app.wait()
            reader.join(timeout=2)
    values = sorted(analyze(lines, max(6, seconds // 2 - 5)))
    stats = [values[math.ceil(p * len(values) / 100) - 1] for p in (50, 95, 99)]
    print(f"{codec}  n={len(values)}  absolute A/V offset p50/p95/p99 (ms)  {stats}", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seconds", type=int, default=60, help="playback per codec, minimum 30")
    parser.add_argument("--codec", choices=("truehd", "ac3", "both"), default="both")
    args = parser.parse_args()
    if args.seconds < 30 or not APP.exists():
        parser.error("requires --seconds >= 30 and a release build")
    with tempfile.TemporaryDirectory(prefix="blaze-av-") as folder:
        root = Path(folder)
        helper = root / "control"
        subprocess.run(["swiftc", "-parse-as-library", ROOT / "scripts/hdr/capture.swift",
                        "-o", helper], check=True)
        for codec in (["truehd", "ac3"] if args.codec == "both" else [args.codec]):
            play(root, helper, codec, args.seconds)
