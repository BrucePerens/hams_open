# SPDX-License-Identifier: AGPL-3.0-or-later
"""ammeter_draw on synthetic logs."""

import pathlib
import sys
import tempfile
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import ammeter_draw as ad  # noqa: E402


def log(rows, head="time,amps"):
    return [head] + rows


class Ammeter(unittest.TestCase):
    def test_constant_draw(self):
        rows = ad.read_log(log([f"{t},0.40" for t in range(0, 3601, 60)]), 50.0)
        s = ad.summarise(rows, 5200, 0.48, 25)
        self.assertAlmostEqual(s["mean_w"], 20.0, places=6)
        self.assertAlmostEqual(s["wh_per_day"], 480.0, places=4)
        self.assertAlmostEqual(s["covered_h"], 1.0)
        self.assertTrue(s["below_deadband"])
        self.assertIn("reads 0.00 A", ad.report(s, 0.48, 25))

    def test_iso_times_volts_column_and_gap(self):
        rows = ad.read_log(log(["2026-12-20T00:00:00Z,1.0,52", "2026-12-20T00:01:00Z,1.0,52", "2026-12-20T01:00:00Z,1.0,52",
                                "2026-12-20T01:01:00Z,1.0,52", "", ], "time,amps,volts"), 99)
        s = ad.summarise(rows, 5200, 0.48, 25)
        self.assertEqual(len(s["gaps"]), 1)
        self.assertAlmostEqual(s["mean_w"], 52.0)
        self.assertFalse(s["below_deadband"])

    def test_peaks_over_deadband_noted(self):
        rows = ad.read_log(log(["0,0.1", "60,0.9", "120,0.1"]), 52)
        self.assertIn("partly right", ad.report(ad.summarise(rows, 5200, 0.48, 25), 0.48, 25))

    def test_bad_input(self):
        for bad, msg in ((["a,b", "0,1"], "header"), (log(["0,1"]), "two samples"), (log(["0,1", "x,2"]), "line 3"), (log(["0,1", "60,nan"]), "finite"), (log(["inf,1", "60,1"]), "bad time")):
            with self.assertRaisesRegex(ValueError, msg):
                ad.read_log(bad, 52)

    def test_cli(self):
        with tempfile.NamedTemporaryFile("w", suffix=".csv") as f:
            f.write("time,amps\n0,0.5\n60,0.5\n")
            f.flush()
            self.assertEqual(ad.main([f.name]), 0)
        self.assertEqual(ad.main(["/nonexistent.csv"]), 2)


if __name__ == "__main__":
    unittest.main()
