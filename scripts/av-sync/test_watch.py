import unittest

from watch import timing


class TimingTests(unittest.TestCase):
    def test_seek_cost_separates_demux_and_decoded_preroll(self):
        result = timing("[blaze-video] seek target=32.5s mode=keyframe demux=38ms "
                        "runup=154 frames total=431ms /personal/movie.mkv")
        self.assertEqual(result, "seek target=32.5s demux=38ms runup=154 total=431ms")

    def test_only_numeric_playback_fields_are_forwarded(self):
        self.assertIsNone(timing("PB[12.5] opening /personal/movie.mkv"))
        self.assertIsNone(timing("[blaze-video] other pos=1.2s /personal/movie.mkv"))
        line = "[blaze-video] session diag: dropped=2 (+1) rebuf=1 pos=55.1s av_ms=-10.4 output_ms=3.0 correction_ms=+4.0 sample_age_ms=14"
        result = timing(line + " /personal/movie.mkv")
        self.assertIn("av_ms=-10.4", result)
        self.assertIn("rebuf=1", result)
        self.assertNotIn("personal", result)
        self.assertIn("rebuffer", timing("[blaze-video] rebuffer pos=55.1s sync=unpaired audio=Paused"))
        self.assertIn("underrun", timing("PB[12.1] session audio underrun, resuming at 4.1s"))

    def test_quiet_unless_io_or_main_thread_is_slow(self):
        prefix = "[blaze-video] src read diag: 2.0s — 7 reads, avg 2.0ms max "
        self.assertIsNone(timing(prefix + "4.2ms, window 98%"))
        self.assertIn("window=10%", timing(prefix + "318.2ms, window 10%"))
        self.assertIn("pump", timing("PB[9.0] pump diag: 3.2s — 7 ticks (8/s), 5.0% main busy, avg 3ms max 1.0ms"))
