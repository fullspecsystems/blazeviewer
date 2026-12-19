"""Run the Mac dev app with live, filtered playback diagnostics until it quits.

Open a movie normally in the new instance. This script accepts no media paths
and writes no log file. Only timing, counters and playback events go to the
terminal. Your terminal may retain scrollback. Leave it open until Blaze exits.
"""
import os
from pathlib import Path
import pty
import re
import select
import subprocess
import time
import tty

APP = Path(__file__).resolve().parents[2] / "target/swift-host/release/Blaze Viewer.app"
EVENT = re.compile(r"^\[blaze-video\] (session diag:|seek-ack|seek|reanchor|pause|resume|rebuffer|audio-buffering|audio-playing) ")
FIELD = re.compile(r"\b(?:dropped|rebuf|pos|av_ms|output_ms|correction_ms|sample_age_ms|target|target_ms|demux|runup|total)=[+-]?\d+(?:\.\d+)?(?:ms|s)?\b")
SLOW = re.compile(r"^(?:PB\[[\d.]+\] (pump)|\[blaze-video\] (src read|demux stall)) diag: ([\d.]+)s .*?max ([\d.]+)ms")


def timing(line):
    """Reconstruct from an allowlist. Never relay arbitrary stderr or media metadata."""
    if event := EVENT.match(line):
        fields = FIELD.findall(line)
        if re.search(r"\bsync=seek_wait\b", line):
            fields.append("sync=seek_wait")
        return " ".join([event[1].removesuffix(" diag:"), *fields])
    if re.match(r"^PB\[[\d.]+\] session audio underrun,", line):
        return "audio underrun"
    if slow := SLOW.match(line):
        if float(slow[4]) >= 40 or float(slow[3]) >= 3:
            fill = re.search(r"window (\d+)%", line)
            return (f"{slow[1] or slow[2]} interval={slow[3]}s max={slow[4]}ms"
                    + (f" window={fill[1]}%" if fill else ""))
    return None


def watch(app, args=()):
    # LaunchServices needs a path for stderr. Use an anonymous terminal device,
    # never a temporary file containing unfiltered output.
    master, slave = pty.openpty()
    try:
        tty.setraw(slave)
        start = time.monotonic()
        process = subprocess.Popen(["open", "-n", "-W", "--env", "PB_TRACE=1",
                                    "--env", "PB_VIDEO_DIAG=1", "--stderr",
                                    os.ttyname(slave), app, *args])
        pending = b""
        while True:
            if not select.select([master], [], [], 0.25)[0]:
                if process.poll() is not None:
                    return process.returncode
                continue
            chunk = os.read(master, 65536)
            if not chunk:
                return process.wait()
            *lines, pending = (pending + chunk).split(b"\n")
            pending = pending[-8192:]
            for line in lines:
                if output := timing(line.decode(errors="replace")):
                    print(f"+{time.monotonic() - start:.1f}s {output}", flush=True)
    finally:
        os.close(master)
        os.close(slave)


if __name__ == "__main__":
    if not APP.is_dir():
        raise SystemExit("Build the Mac app with scripts/build-swift-host.sh --release first.")
    print("Open the movie in the new Blaze window. Quit that window to finish.")
    raise SystemExit(watch(APP))
