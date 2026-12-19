"""python3 -m unittest discover -s scripts/av-sync"""
import unittest

from check import analyze


def trace(offsets):
    lines = ["[blaze-video] pause pos=1", "[blaze-video] resume pos=1",
             "[blaze-video] seek target_ms=2000", "[blaze-video] seek-ack av_ms=+210.0",
             "[blaze-video] seek target_ms=1000", "[blaze-video] seek-ack av_ms=-110.0"]
    return lines + [f"[blaze-video] session diag: pos={i*2}.0s av_ms={ms:+.1f} sample_age_ms=8"
                    for i, ms in enumerate(offsets)]


class SessionTests(unittest.TestCase):
    def test_one_spike_or_seek_ack_is_not_sustained_drift(self):
        self.assertEqual(analyze(trace([0, 20, -120, 0, 21]), 5), [0, 20, 120, 0, 21])

    def test_sustained_lead_or_lag_fails_even_if_the_overall_median_is_small(self):
        for signed in (150, -150):
            with self.assertRaisesRegex(ValueError, "sustained"):
                analyze(trace([0]*20 + [signed]*3 + [0]*20), 5)

    def test_check_needs_recovery_before_pause_and_after_the_last_seek(self):
        missing_recovery = ["session audio underrun", "[blaze-video] session diag: av_ms=+312.0 sample_age_ms=10"]
        with self.assertRaisesRegex(ValueError, "refill"):
            analyze(missing_recovery + trace([10]*10), 5)
        with self.assertRaisesRegex(ValueError, "seek"):
            analyze(trace([10]*10) + ["[blaze-video] seek target_ms=1300"], 5)

    def test_missing_events_stale_audio_and_short_runs_do_not_pass(self):
        good = trace([1]*10)
        for invalid in [good[2:], good[:-8], good[:5]+good[6:],
                        [s.replace("age_ms=8", "age_ms=3000") for s in good]]:
            with self.assertRaises(ValueError):
                analyze(invalid, 5)
