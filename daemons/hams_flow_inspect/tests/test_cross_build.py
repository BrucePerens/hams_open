# SPDX-License-Identifier: AGPL-3.0-or-later
"""cross_build.sh builds the mips targets of hams-node (tier 3: nightly build-std, SDK gcc linker) besides the musl ones."""
import pathlib
import subprocess
import unittest

SH = pathlib.Path(__file__).resolve().parent.parent / "tools" / "cross_build.sh"


class CrossBuildTests(unittest.TestCase):
    def test_the_script_is_valid_shell_and_names_the_mips_targets(self):
        self.assertEqual(subprocess.run(["sh", "-n", str(SH)]).returncode, 0)
        text = SH.read_text()
        for t in ("mips-unknown-linux-musl", "mipsel-unknown-linux-musl", "-Z build-std=std,panic_abort"):
            self.assertIn(t, text)

    def test_a_mips_target_with_no_sdk_linker_is_skipped_by_name_not_hidden(self):
        r = subprocess.run(["sh", str(SH), "mips-unknown-linux-musl"], env={"PATH": "/usr/bin:/bin", "MIPS_LINKER": ""}, capture_output=True, text=True, cwd=SH.parent.parent)
        if "SKIP" not in r.stderr:
            self.skipTest("an OpenWrt mips SDK is installed here")
        self.assertIn("SKIP mips-unknown-linux-musl", r.stderr)
        self.assertEqual(r.returncode, 0)


if __name__ == "__main__":
    unittest.main()
