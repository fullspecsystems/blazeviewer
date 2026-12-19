import json
import unittest
from pathlib import Path

from soak import Stats, analyze, media, select_cases


class SoakTests(unittest.TestCase):
    def test_display_burst_requires_delivery_and_flags_stalls(self):
        stats = Stats({})
        stats.observe("SOAK display count=6 draws=0 us=152", 1)
        stats.observe("SOAK display count=6 draws=1 us=403000", 2)
        stats.observe("SOAK display count=6 draws=0 us=150", 3)
        stats.observe("SOAK screen_changes count=23", 4)
        report = stats.report() | {"sequence": "display"}
        self.assertEqual(report["screen_changes"], 23)
        self.assertEqual(report["display_notifications"], 18)
        self.assertEqual(report["display_max_us"], 403000)
        self.assertIn("display_stall", analyze(report))
        self.assertIn("display_draws", analyze(report))
        self.assertNotIn("display_incomplete", analyze(report))
        self.assertIn("display_incomplete", analyze({"sequence": "display"}))
        self.assertNotIn("display_draws", analyze(report | {"display_draws": 0}))

    def test_clock_wait_after_seek_can_persist_despite_a_good_initial_pair(self):
        stats = Stats({"tracks": 1})
        base = "[blaze-video] session diag: dropped=0 rebuf=0 pos=15.2s sample_age_ms=5 "
        stats.observe(base + "av_ms=-12.0", 2)
        stats.observe("SOAK seek target=12000", 3)
        for t in [5, 7]:
            stats.observe(base + "sync=seek_wait", t)
        self.assertNotIn("seek_clock_wait", analyze(stats.report()))
        stats.observe(base + "sync=seek_wait /secret/film", 9)
        self.assertIn("seek_clock_wait", analyze(stats.report()))
        self.assertNotIn("secret", json.dumps(stats.trace))

    def test_unanswered_seek_does_not_silence_stall_detector(self):
        stats = Stats({})
        stats.observe("SOAK seek target=52000", 0)
        stats.observe("SOAK frame pts=1000", 1)
        stats.observe("SOAK frame pts=2000", 3)
        stats.observe("SOAK frame pts=2040", 4)
        r = stats.report()
        self.assertIn("seek_unconfirmed", analyze(r))
        self.assertEqual(r["worst_gap_ms"], 1000)

    def test_timer_coverage_during_playback_excludes_startup(self):
        stats = Stats({})
        stats.observe("SOAK tick pos=0 playing=0 timer=1", 0)
        stats.observe("SOAK tick pos=250 playing=1 timer=1", 0.25)
        stats.observe("SOAK tick pos=500 playing=1 timer=0", 0.50)
        self.assertEqual(stats.report()["playing_timer_ticks"], 1)

    def test_an_open_audio_track_list_and_frozen_player_are_visible(self):
        s = Stats({"tracks": 8})
        s.observe("SOAK playing", 0)
        s.observe("SOAK tracks count=0", 1)
        for tick in range(35):
            s.observe("SOAK tick pos=100 playing=1 timer=0", tick / 4)
        self.assertEqual(s.last_progress, 0)
        self.assertIn("track_count", analyze(s.report()))
        self.assertGreaterEqual(s.report()["stuck_seconds"], 7)

    def test_probe_selects_actual_video_excludes_attached_pictures(self):
        row = media(
            Path("/secret/name.mkv"),
            {
                "streams": [
                    {
                        "codec_type": "video",
                        "codec_name": "mjpeg",
                        "disposition": {"attached_pic": 1},
                    },
                    {
                        "codec_type": "video",
                        "codec_name": "hevc",
                        "width": 3840,
                        "height": 2160,
                        "color_transfer": "smpte2084",
                        "avg_frame_rate": "24000/1001",
                    },
                    {"codec_type": "audio", "codec_name": "dts", "channels": 8},
                ]
                * 2,
                "format": {"duration": "7200", "bit_rate": "50000000"},
            },
        )
        self.assertEqual((row["video"], row["hdr"], row["tracks"]), ("hevc", "pq", 2))
        self.assertAlmostEqual(row["fps"], 23.976, places=2)
        self.assertNotIn("secret", json.dumps(Stats(row).report()))
        low = dict(row, path=Path("b.mkv"), width=1280, tracks=1, hdr="sdr")
        choices = select_cases([low, row], None)
        self.assertEqual(choices[0], row)
        self.assertIn(low, choices)

    def test_only_sustained_fresh_av_skew_counts(self):
        stats = Stats({})
        for i, age in enumerate([40, 40, 1200, 40, 40, 40, 40]):
            stats.observe(
                f"[blaze-video] session diag: dropped=2 (+0) rebuf=1 pos={2 * i}.0s av_ms=-123.1 sample_age_ms={age}",
                2 * i,
            )
        result = stats.report()
        self.assertEqual(result["skew_runs"], 1)
        self.assertEqual(result["paired"], 6)
        self.assertEqual(result["dropped"], 2)
        self.assertEqual(result["rebuffer"], 1)

    def test_pause_and_seek_are_not_stalls(self):
        stats = Stats({})
        for t, line in [
            (1, "SOAK start"),
            (2, "SOAK frame pts=1000"),
            (3, "SOAK pause"),
            (5, "SOAK resume"),
            (6, "SOAK frame pts=1040"),
            (7, "SOAK seek target=73000"),
            (9, "SOAK frame pts=73020"),
            (9.04, "SOAK frame pts=73060"),
            (12.24, "SOAK frame pts=73100"),
        ]:
            stats.observe(line, t)
        self.assertEqual(stats.report()["frame_stalls"], 1)
        self.assertEqual(stats.report()["seek_ms"], [2000])
        self.assertEqual(stats.report()["worst_gap_ms"], 3200)

    def test_does_not_leak_or_pass_a_silent_run(self):
        stats = Stats({})
        for line in [
            "PB[5.8] opening /secret/film",
            "SOAK frame pts=0 /secret/film",
            "SOAK error /secret/film",
            "[blaze-video] src read diag: 2.1s — 12 reads, avg 14.3ms max 514.3ms, window 1%",
        ]:
            stats.observe(line, 0)
        report = stats.report()
        self.assertNotIn("secret", json.dumps(report))
        self.assertEqual(report["read_max_ms"], 514)
        self.assertIn("no_playback", analyze(report))
