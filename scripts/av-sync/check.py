#!/usr/bin/env python3
"""Play synthetic silent 23.976 fps MKVs in the release Mac app and measure A/V sync.

Run scripts/build-swift-host.sh --release first. Requires ffmpeg with libx265,
TrueHD and AC-3. The temporary test build drives the player directly. No screen
capture, microphone, keystrokes or Accessibility permission. The test stalls
the audio feeder, pauses, resumes and seeks. Use --burst 12 for rapid scrubbing
or --seconds 1800 for a longer run. This checks the media clock, not lip-sync
at the physical display and speakers.
"""
import argparse
import math
import shutil
from pathlib import Path
import re
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[2]
APP = ROOT / "target/swift-host/release/Blaze Viewer.app"
PREFIX = "[blaze-video] "
SAMPLE = re.compile(r"av_ms=([+-][0-9.]+).*sample_age_ms=(\d+)")


def analyze(lines, minimum):
    """A smoke alarm, not a perceptual threshold. Three bad polls span about 4 s."""
    events = []
    offsets = []
    streak = 0
    waiting_for_refill = False
    waiting_for_seek = False
    for line in lines:
        if "session audio underrun" in line:
            waiting_for_refill = True
        if not line.startswith(PREFIX):
            continue
        event = line[len(PREFIX):].split(" ", 1)[0]
        if event != "session":
            events.append(event)
            if event in ("pause", "seek"):
                if waiting_for_refill:
                    raise ValueError("did not recover from refill before changing position")
                streak = 0
            if event == "seek":
                waiting_for_seek = True
            elif event == "seek-ack":
                waiting_for_seek = False
            continue
        match = SAMPLE.search(line)
        if not match or int(match[2]) > 750:
            streak = 0
            continue
        offset = float(match[1])
        if abs(offset) < 100:
            waiting_for_refill = False
        offsets.append(abs(offset))
        streak = streak + 1 if abs(offset) >= 100 else 0
        if streak >= 3:
            raise ValueError(f"sustained A/V offset at sample {len(offsets)}, last {offset:+.1f} ms")
    if any(name not in events for name in ("pause", "resume")):
        raise ValueError("pause/resume missing")
    if waiting_for_refill:
        raise ValueError("no recovery after refill")
    if waiting_for_seek or events.count("seek") < 2 or events.count("seek-ack") < 2:
        raise ValueError("missing seek or audio acknowledgement")
    if len(offsets) < minimum:
        raise ValueError(f"only {len(offsets)} fresh, paired samples, expected at least {minimum}")
    return offsets


def build_test_app(root):
    # Compile the control sequence into a separate, ad-hoc signed copy. Do not
    # modify the development bundle or the version installed in Applications.
    sdk = subprocess.check_output(["xcrun", "--sdk", "macosx", "--show-sdk-version"], text=True).strip()
    swift = ["swift", "build", "--package-path", ROOT / "mac", "-c", "release"]
    subprocess.run(swift + ["--product", "BlazeViewerMac", "-Xswiftc", "-DBLAZE_AV_SYNC_QA",
                            "-Xlinker", "-platform_version", "-Xlinker", "macos",
                            "-Xlinker", "14.0", "-Xlinker", sdk], check=True)
    products = Path(subprocess.check_output(swift + ["--show-bin-path"], text=True).strip())
    app = root / APP.name
    shutil.copytree(APP, app, symlinks=True)
    shutil.copy2(products / "BlazeViewerMac", app / "Contents/MacOS/Blaze Viewer")
    subprocess.run(["codesign", "--force", "--sign", "-", app], check=True)
    return app


def play(root, app, codec, seconds, burst):
    home = root / codec
    home.mkdir()
    movie = home / "timing.mkv"
    subprocess.run([
        "ffmpeg", "-nostdin", "-v", "error", "-f", "lavfi", "-i",
        "testsrc2=size=480x270:rate=24000/1001", "-f", "lavfi", "-i",
        "anullsrc=r=48000:cl=5.1", "-t", str(seconds + 30 + burst + seconds // 10), "-pix_fmt", "yuv420p10le",
        "-c:v", "libx265", "-preset", "ultrafast", "-x265-params",
        "pools=4:keyint=48:log-level=error", "-c:a", codec, "-strict", "experimental", movie,
    ], check=True)
    # The release host sometimes launches without a window outside LaunchServices.
    log = home / "session.log"
    subprocess.run(["open", "-n", "-W", "--env", f"HOME={home}", "--env", f"CFFIXED_USER_HOME={home}",
                    "--env", "PB_TRACE=1", "--env", f"PB_QA_SECONDS={seconds}", "--env",
                    f"PB_QA_PAIRS={burst}", "--stderr", log, app, "--args",
                    "--windowed", "--mute", "--scale", "fit", movie], check=True,
                   timeout=seconds + burst + 35)
    with log.open(errors="replace") as lines:
        events = [s for s in lines if s.startswith(PREFIX) or "session audio underrun" in s]
    seeks = sum(line.startswith(PREFIX + "seek ") for line in events)
    gaps = sum("session audio underrun" in line for line in events)
    print(f"{codec}  {seeks} seeks  {gaps} underruns", flush=True)
    if not gaps or seeks < 2 + burst * 2:
        raise ValueError("test did not exercise the expected underrun and seeks")
    values = sorted(analyze(events, max(6, seconds // 2 - 5)))
    stats = [values[math.ceil(p * len(values) / 100) - 1] for p in (50, 95, 99)]
    print(f"{codec}  n={len(values)}  absolute A/V offset p50/p95/p99 (ms)  {stats}", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seconds", type=int, default=60, help="playback per codec, minimum 30")
    parser.add_argument("--burst", type=int, default=0, help="additional rapid forward/back pairs")
    parser.add_argument("--codec", choices=("truehd", "ac3", "both"), default="both")
    args = parser.parse_args()
    if args.seconds < 30 or args.burst < 0 or not APP.exists():
        parser.error("requires --seconds >= 30 and a release build")
    with tempfile.TemporaryDirectory(prefix="blaze-av-") as folder:
        root = Path(folder)
        app = build_test_app(root)
        for codec in (["truehd", "ac3"] if args.codec == "both" else [args.codec]):
            play(root, app, codec, args.seconds, args.burst)
