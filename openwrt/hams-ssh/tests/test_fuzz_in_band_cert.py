# SPDX-License-Identifier: GPL-2.0-or-later
"""Replays the inputs of past fuzz findings (fuzz/regress) through the libFuzzer harness built against the patched Dropbear source."""
import pathlib
import shutil
import subprocess
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parents[1]


@unittest.skipUnless(shutil.which("clang"), "needs clang with libFuzzer")
class FuzzRegress(unittest.TestCase):
    def test_past_findings_stay_fixed(self):
        # over_limit_gap.bin: a chain over HAMS_CERT_MAX with a short line after the long ones. The long line used to be dropped and the short one
        # spliced on after the gap; the chain is now marked over and hams_check_peer refuses it.
        with tempfile.TemporaryDirectory() as work:
            result = subprocess.run([str(HERE / "fuzz" / "run_fuzz.sh"), "0", work], capture_output=True, text=True, timeout=900)
        self.assertEqual(result.returncode, 0, result.stdout[-2000:] + result.stderr[-2000:])


if __name__ == "__main__":
    unittest.main()
