#!/usr/bin/env python3
"""Run private Mac playback checks. See README.md before starting a long run."""

import argparse
import json
import math
import os
import plistlib
import re
import selectors
import subprocess
import tempfile
import time
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime
from fractions import Fraction
from pathlib import Path

from watch import timing

LAB = Path(__file__).resolve().parents[2] / "target/movie-lab"
APP = LAB / "Blaze Movie Lab.app/Contents"
SUFFIXES = {
    ".mkv",
    ".mp4",
    ".wmv",
    ".m4v",
    ".avi",
    ".asf",
    ".qt",
    ".3gp",
    ".3g2",
    ".mts",
    ".m2ts",
    ".webm",
    ".mov",
    ".mpeg",
    ".mpg",
}
CODECS = {
    "h264",
    "hevc",
    "av1",
    "vp9",
    "vp8",
    "mpeg4",
    "mpeg2video",
    "vc1",
    "wmv3",
    "prores",
    "truehd",
    "dts",
    "eac3",
    "ac3",
    "aac",
    "opus",
    "flac",
    "mp3",
    "pcm_bluray",
    "pcm_s16le",
    "pcm_s24le",
    "vorbis",
    "alac",
}


def media(path, info):
    def codec(stream):
        key = stream.get("codec_name")
        return key if key in CODECS else "other"

    streams = info["streams"]
    v = next(
        s
        for s in streams
        if s["codec_type"] == "video" and not s.get("disposition", {}).get("attached_pic")
    )
    audio = [s for s in streams if s["codec_type"] == "audio"]
    fmt = info["format"]
    duration = float(fmt["duration"])
    if not 0 < duration < 86400:
        raise ValueError()
    try:
        rate = float(Fraction(v["avg_frame_rate"]))
    except (KeyError, ValueError, ZeroDivisionError):
        rate = 0
    return {
        "path": path,
        "video": codec(v),
        "width": int(v["width"]),
        "height": int(v["height"]),
        "hdr": {"smpte2084": "pq", "arib-std-b67": "hlg"}.get(v.get("color_transfer"), "sdr"),
        "fps": rate,
        "duration": duration,
        "bitrate": int(fmt.get("bit_rate", 0)),
        "tracks": len(audio),
        "audio": sorted(set(map(codec, audio))),
        "channels": max((int(a.get("channels", 0)) for a in audio), default=0),
    }


def probe(path):
    try:
        data = subprocess.check_output(
            [
                "ffprobe",
                "-v",
                "error",
                "-probesize",
                "5000000",
                "-analyzeduration",
                "3000000",
                "-show_entries",
                (
                    "stream=codec_type,codec_name,width,height,avg_frame_rate,"
                    "color_transfer,channels:stream_disposition=attached_pic:format=duration,bit_rate"
                ),
                "-of",
                "json",
                path,
            ],
            stdin=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            timeout=18,
        )
        return media(path, json.loads(data))
    except (OSError, ValueError, KeyError, StopIteration, subprocess.SubprocessError):
        return None


def catalog(folder):
    paths = []
    for parent, dirs, files in os.walk(folder):
        dirs[:] = [d for d in dirs if not d.startswith(".")]
        for name in files:
            p = Path(parent) / name
            if name.startswith(".") or p.suffix.lower() not in SUFFIXES:
                continue
            try:
                if not p.is_symlink() and p.is_file() and p.stat().st_size > 100_000_000:
                    paths.append(p)
            except OSError:
                continue  # A disconnected share or a file moved during the scan.
    with ThreadPoolExecutor(max_workers=2) as pool:
        return [m for m in pool.map(probe, sorted(paths)) if m and m["duration"] >= 300]


def select_cases(rows, anchor):
    """Greedily cover new formats, then prefer demanding streams."""
    candidates = list(rows)
    selected = []
    seen = set()

    def features(m):
        return {
            m["path"].suffix.lower(),
            m["video"],
            m["hdr"],
            *m["audio"],
            f"tracks-{min(m['tracks'], 5)}",
            f"fps-{round(m['fps'])}",
            "4k" if m["width"] >= 3800 else "hd",
        }

    def score(m):
        return (len(features(m) - seen), m["tracks"], m["bitrate"])

    def take(m):
        if m in candidates:
            candidates.remove(m)
            selected.append(m)
            seen.update(features(m))

    if anchor:
        take(anchor)
    if candidates:
        take(max(candidates, key=lambda m: (m["width"], m["hdr"] != "sdr", m["bitrate"])))
    if candidates:
        take(max(candidates, key=lambda m: (m["tracks"], m["channels"], m["bitrate"])))
    while candidates:
        take(max(candidates, key=score))
    return selected


def survey(rows):
    print(
        json.dumps(
            {
                "count": len(rows),
                "video": Counter(m["video"] for m in rows),
                "audio": Counter(a for m in rows for a in m["audio"]),
                "hdr": Counter(m["hdr"] for m in rows),
                "uhd": sum(m["width"] >= 3800 for m in rows),
                "max_tracks": max((m["tracks"] for m in rows), default=0),
                "peak_mbps": max((m["bitrate"] // 1000000 for m in rows), default=0),
            }
        ),
        flush=True,
    )


class Stats:
    """Only numeric observations and fixed labels survive parsing. No raw stderr."""

    def __init__(self, row):
        self.row = row
        self.count = Counter()
        self.start = self.last_frame = self.last_tick = self.last_progress = None
        self.prev_pts = self.position = self.target = None
        self.settle_until = 0
        self.seeks = []
        self.paused = False
        self.offsets = []
        self.streak = 0
        self.waits = 0
        self.events = []
        self.transfer = set()
        self.trace = []
        self.last_sample = -100
        self.stuck = 0

    def mark(self, t, kind, value=0):
        if len(self.events) < 150:
            self.events.append([round(t, 2), kind, round(value)])

    def command(self, name, t):
        self.last_frame = self.prev_pts = self.last_progress = None
        self.streak = 0
        self.waits = 0
        self.paused = name == "pause"
        self.settle_until = t + 1
        self.mark(t, name)

    def observe(self, line, t):
        c = self.count
        if match := re.fullmatch(r"SOAK screen_changes count=(\d+)", line):
            c["screen_changes"] = int(match[1])
            return
        if match := re.fullmatch(r"SOAK display count=(\d+) draws=(\d+) us=(\d+)", line):
            c["display_notifications"] += int(match[1])
            c["display_draws"] += int(match[2])
            c["display_max_us"] = max(c["display_max_us"], int(match[3]))
            return
        if match := re.fullmatch(r"SOAK frame pts=(\d+)", line):
            pts = int(match[1])
            c["frames"] += 1
            if self.target and abs(self.target[0] - pts) <= 1500:
                self.seeks.append(round((t - self.target[1]) * 1000))
                self.target = None
            elif self.target and t - self.target[1] > 1.5:
                self.mark(t, "seek_unconfirmed")
                c["seek_unconfirmed"] += 1
                self.target = self.last_frame = None
            if self.last_frame is not None and not self.paused and not self.target:
                gap = round((t - self.last_frame) * 1000)
                c["worst_gap_ms"] = max(c["worst_gap_ms"], gap)
                if gap >= 250:
                    self.mark(t, "frame_gap_ms", gap)
                    c["frame_stalls"] += 1
                if 0 < pts - self.prev_pts < 2000:
                    c["pts_span"] += pts - self.prev_pts
                    c["intervals"] += 1
            self.last_frame, self.prev_pts = t, pts
            return
        if match := re.fullmatch(r"SOAK tick pos=(\d+) playing=([01]) timer=([01])", line):
            pos, playing, timer = map(int, match.groups())
            c["ticks"] += 1
            c["timer_ticks"] += timer
            if self.last_tick is not None and t - self.last_tick > 0.85:
                self.mark(t, "main_gap_ms", (t - self.last_tick) * 1000)
                c["main_gaps"] += 1
            if pos != self.position or self.last_progress is None:
                self.last_progress = t
                self.position = pos
                self.stuck = 0
            elif (
                c["playing"]
                and not self.paused
                and t - self.last_progress > 1
                and t > self.settle_until
            ):
                if not self.stuck:
                    self.mark(t, "playhead_stuck")
                secs = int(t - self.last_progress)
                c["stuck_seconds"] += secs - self.stuck
                self.stuck = secs
            if playing:
                c["playing_ticks"] += 1
                c["playing_timer_ticks"] += timer
            self.last_tick = t
            return
        if line in (
            "SOAK start",
            "SOAK playing",
            "SOAK done",
            "SOAK pause",
            "SOAK resume",
            "SOAK switch",
        ):
            name = line.split()[1]
            c[name] += 1
            if name == "start":
                self.start = t
            if name == "playing" and self.start is not None:
                c["start_ms"] = round(1000 * (t - self.start))
            self.command(name, t)
        elif match := re.fullmatch(r"SOAK seek target=(\d+)", line):
            self.command("seek", t)
            self.target = (int(match[1]), t)
            c["seek"] += 1
        elif match := re.fullmatch(r"SOAK poster width=(\d+) height=(\d+)", line):
            if self.start is None and int(match[1]) <= 1500:
                c["small_poster"] += 1
        elif match := re.fullmatch(
            r"SOAK planar transfer=(SrgbLike|Parametric|Pq|Hlg) color=([01])", line
        ):
            self.transfer.add({"Pq": "pq", "Hlg": "hlg"}.get(match[1], "sdr"))
            c["planar_samples"] += 1
            c["chroma_samples"] += int(match[2])
        elif line.startswith("[blaze-render] present_slot") and "REFUSED" in line:
            c["slot_rejections"] += 1
        elif line.startswith("PB draw presented=false"):
            c["unpresented"] += 1
        elif line == "SOAK switched ok=0":
            c["switch_errors"] += 1
        elif line == "SOAK switched ok=1":
            c["switch_ok"] += 1
        elif match := re.fullmatch(r"SOAK tracks count=(\d+)", line):
            c["picker_rows"] = int(match[1])
        elif re.match(r"PB\[[\d.]+\] session audio \d+: .*failed", line):
            c["audio_errors"] += 1
        elif event := timing(line):

            def field(key, default=0):
                match = re.search(rf"\b{key}=([-+\d.]+)", event)
                return float(match[1]) if match else default

            if event.startswith("session "):
                c["dropped"] = max(c["dropped"], int(field("dropped")))
                c["rebuffer"] = max(c["rebuffer"], int(field("rebuf")))
                c["session_samples"] += 1
                if "sync=seek_wait" in event and t >= self.settle_until and not self.paused:
                    self.waits += 1
                    if self.waits == 3:
                        c["seek_clock_wait"] += 1
                        self.mark(t, "seek_clock_wait")
                else:
                    self.waits = 0
                if (
                    field("sample_age_ms", 9999) <= 750
                    and "av_ms=" in event
                    and t >= self.settle_until
                    and not self.paused
                ):
                    offset = field("av_ms")
                    self.offsets.append(offset)
                    if t - self.last_sample > 3.5:
                        self.streak = 0
                    self.last_sample = t
                    self.streak = self.streak + 1 if abs(offset) >= 100 else 0
                    if self.streak == 3:
                        c["skew_runs"] += 1
                        self.mark(t, "av_ms", offset)
                else:
                    self.streak = 0
            elif event.startswith("audio underrun"):
                c["underruns"] += 1
                self.mark(t, "underrun")
            elif event.startswith(("src read", "demux stall", "pump")):
                name = {"src": "read", "demux": "demux", "pump": "pump"}[event.split()[0]]
                delay = round(field("max"))
                key = name + "_max_ms"
                c[key] = max(c[key], delay)
                if delay >= 250:
                    self.mark(t, key, delay)
            if len(self.trace) < 8000 and (
                not self.trace or not event.startswith("session ") or t - self.trace[-1][0] >= 10
            ):
                self.trace.append([round(t, 1), event])

    def report(self):
        c = self.count
        values = sorted(abs(a) for a in self.offsets)
        row = {
            k: self.row[k]
            for k in (
                "video",
                "width",
                "height",
                "hdr",
                "tracks",
                "audio",
                "channels",
                "fps",
            )
            if k in self.row
        }
        return dict(
            row | dict(c),
            paired=len(values),
            seek_ms=self.seeks,
            skew_runs=c.get("skew_runs", 0),
            transfer=sorted(self.transfer),
            frame_stalls=c.get("frame_stalls", 0),
            worst_gap_ms=c.get("worst_gap_ms", 0),
            effective_fps=round(c["intervals"] * 1000 / c["pts_span"], 2) if c["pts_span"] else None,
            av_ms=[values[math.ceil(len(values) * p / 100) - 1] for p in (50, 95, 99)]
            if values
            else [],
            events=self.events,
        )


def analyze(r):
    issues = []
    if r.get("sequence") == "display":
        if r.get("display_notifications") != 18:
            issues.append("display_incomplete")
        if r.get("display_draws"):
            issues.append("display_draws")
        if r.get("display_max_us", 0) >= 250_000:
            issues.append("display_stall")
    if not r.get("playing") or not r.get("playing_ticks"):
        issues.append("no_playback")
    if not r.get("done") or r.get("exit_code", 0):
        issues.append("incomplete")
    if not r.get("small_poster"):
        issues.append("poster_unverified")
    for key in (
        "slot_rejections",
        "seek_unconfirmed",
        "seek_clock_wait",
        "main_gaps",
        "skew_runs",
        "switch_errors",
        "frame_stalls",
        "stuck_seconds",
        "rebuffer",
        "underruns",
        "audio_errors",
    ):
        if r.get(key):
            issues.append(key)
    if r.get("session_samples", 0) > 3 and r.get("tracks") and not r.get("paired"):
        issues.append("missing_clock")
    if "picker_rows" in r and r["picker_rows"] != r.get("tracks"):
        issues.append("track_count")
    if r.get("picker_rows", 0) > 1 and not r.get("switch"):
        issues.append("unknown_audio_track")
    if r.get("frames", 0) > 50 and not r.get("transfer"):
        issues.append("nonplanar")
    if r.get("transfer") and r.get("hdr") not in r["transfer"]:
        issues.append("transfer_mismatch")
    if r.get("planar_samples", 0) >= 20 and not r.get("chroma_samples"):
        issues.append("neutral_chroma")
    if r.get("effective_fps") and r.get("fps") and abs(r["effective_fps"] / r["fps"] - 1) > 0.05:
        issues.append("check_cadence")
    if max(r.get("seek_ms", []), default=0) > 1500:
        issues.append("slow_seek")
    return issues


def run_case(row, seconds, sequence, report, stop):
    # Only the marked, separate bundle can run here. No unfiltered output goes to disk.
    if not plistlib.loads((APP / "Info.plist").read_bytes()).get("BlazeMovieLab"):
        raise ValueError("Expected the debug-only movie lab")
    stats = Stats(row)
    start = time.monotonic()
    last_update = -30

    def write_report(code=None):
        r = stats.report()
        r.update(
            sequence=sequence,
            elapsed=round(time.monotonic() - start),
            exit_code=code,
            trace=stats.trace,
        )
        r["issues"] = analyze(r) if code is not None else []
        scratch = report.with_suffix(".tmp")
        scratch.write_text(json.dumps(r, indent=1))
        scratch.replace(report)
        return r

    with (
        tempfile.TemporaryDirectory(prefix="blaze-movie-") as home,
        selectors.DefaultSelector() as selector,
    ):
        env = dict(
            os.environ,
            HOME=home,
            CFFIXED_USER_HOME=home,
            PB_TRACE="1",
            PB_VIDEO_DIAG="1",
            BLAZE_MOVIE_LAB=str(seconds),
            BLAZE_MOVIE_FILE=str(row["path"]),
            BLAZE_DURATION=str(row["duration"]),
            BLAZE_SEQUENCE=sequence,
        )
        with subprocess.Popen(
            [APP / "MacOS/Blaze Movie Lab"],
            cwd=home,
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
        ) as app:
            selector.register(app.stderr, selectors.EVENT_READ)
            pending = b""
            try:
                while True:
                    t = time.monotonic() - start
                    if t >= seconds + 35 or stop.exists():
                        stats.mark(t, "watchdog" if not stop.exists() else "stop")
                        break
                    if t - last_update >= 15:
                        write_report()
                        last_update = t
                    if selector.select(0.5):
                        chunk = os.read(app.stderr.fileno(), 65536)
                        if not chunk:
                            break
                        *lines, pending = (pending + chunk).split(b"\n")
                        pending = pending[-4096:]
                        now = time.monotonic() - start
                        for line in lines:
                            stats.observe(line.decode(errors="replace"), now)
                    elif app.poll() is not None:
                        break
                    if t > 45 and (stats.last_tick is None or t - stats.last_tick > 30):
                        stats.mark(t, "no_heartbeat")
                        break
                    if (
                        stats.last_progress is not None
                        and not stats.paused
                        and t - stats.last_progress > 45
                    ):
                        stats.mark(t, "no_progress")
                        break
            finally:
                try:
                    code = app.wait(timeout=2)
                except subprocess.TimeoutExpired:
                    app.kill()
                    code = app.wait()
    return write_report(code)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path, help="movie folder or one file with --display")
    parser.add_argument("--hours", type=float, default=7)
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--trial", action="store_true", help="3 short cases including a track change")
    modes.add_argument("--display", action="store_true", help="exercise display changes on a movie")
    args = parser.parse_args()
    if not 0 < args.hours <= 24:
        parser.error("choose at most 24 hours")
    if args.display:
        row = probe(args.folder.resolve()) if args.folder.is_file() else None
        if not row or row["duration"] < 15:
            parser.error("choose a video file at least 15 seconds long")
    elif not args.folder.is_dir():
        parser.error("choose a mounted, readable directory")
    os.umask(0o077)
    out = LAB / datetime.now().strftime("run-%Y%m%d-%H%M%S")
    out.mkdir(parents=True)
    print(out.name, flush=True)
    if args.display:
        result = run_case(row, 12, "display", out / "display.json", out / "STOP")
        keys = (
            "display_notifications", "display_draws", "display_max_us",
            "worst_gap_ms", "main_gaps", "underruns", "issues",
        )
        print(json.dumps({k: result.get(k, 0) for k in keys}), flush=True)
        (out / "finished").write_text("1 display case\n")
        if result["issues"]:
            raise SystemExit(1)
        return
    folder = args.folder.resolve()
    anchor = os.environ.pop("BLAZE_TEST_ANCHOR", "")
    rows = catalog(folder)
    survey(rows)
    if not rows:
        raise SystemExit("No probeable videos")
    anchor = next((r for r in rows if str(r["path"]) == anchor), None)
    choices = select_cases(rows, anchor)
    if not args.trial:
        # Keep the long steady cases in addition to the short stress cases.
        for index, minimum in [(3, 3800), (8, 1280)]:
            pool = [r for r in rows if r["duration"] > 4800 and r["width"] >= minimum and r != anchor]
            if pool:
                choices.insert(
                    index,
                    max(
                        pool,
                        key=lambda r: r["bitrate"] if index == 3 else r["duration"],
                    ),
                )
    start = time.monotonic()
    stop = out / "STOP"
    deadline = start + args.hours * 3600
    consecutive_failures = 0
    case = 0
    while deadline - time.monotonic() >= 30 and not stop.exists():
        if args.trial and case >= 3:
            break
        row = choices[case % len(choices)]
        if row is anchor:
            sequence, seconds = "concert", 480
        elif case in (3, 8) and row["duration"] > 4800:
            sequence, seconds = "steady", 4500
        else:
            sequence, seconds = "exercise", 1000 if case < 6 else 650
        seconds = min(seconds, row["duration"] * (0.75 if sequence == "exercise" else 0.92))
        if args.trial:
            seconds = 65 if sequence == "concert" else 41
        seconds = min(int(seconds), int(deadline - time.monotonic()) - 8)
        case += 1
        print(
            f"case {case} {sequence} {seconds}s {row['video']} {row['width']}px {row['hdr']} {row['tracks']} tracks",
            flush=True,
        )
        r = run_case(row, seconds, sequence, out / f"case-{case:03}.json", stop)
        print(
            f"  {r['elapsed']}s frames={r.get('frames', 0)} paired={r['paired']} p50/95/99={r['av_ms']} {r['issues']}",
            flush=True,
        )
        consecutive_failures = consecutive_failures + 1 if "incomplete" in r["issues"] else 0
        if consecutive_failures >= 3:
            print("Three failed launches or timeouts. Stopping.", flush=True)
            break
    (out / "finished").write_text(f"{case} cases in {time.monotonic() - start:.1f} seconds\n")


if __name__ == "__main__":
    main()
