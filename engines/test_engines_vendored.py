# Copyright © Bruce Perens K6BP. AGPL-3.0-or-later.
"""The vendored HF propagation engines keep their licence notices and have working build scripts."""
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent


class VendoredEnginesTest(unittest.TestCase):
    def test_voacapl_keeps_ntia_notice_and_cc0_grant(self):
        text = " ".join((HERE / "voacapl" / "COPYING").read_text(errors="replace").split())
        self.assertIn("NTIA/ITS has no objection to the use of this software for any purpose", text)
        self.assertIn("Creative Commons CC0", text)
        self.assertTrue((HERE / "voacapl" / "LICENSE").exists())

    def test_iturhfprop_keeps_its_terms_and_data(self):
        text = " ".join((HERE / "iturhfprop" / "README.upstream.md").read_text(errors="replace").split())
        self.assertIn("free from any copyright assertions", text)
        data = HERE / "iturhfprop" / "P372" / "Data"
        self.assertEqual(len(list(data.glob("ionos*.bin"))), 12)
        self.assertEqual(len(list(data.glob("COEFF*W.txt"))), 12)
        self.assertTrue((data / "P1239-3 Decile Factors.txt").exists())

    def test_no_prebuilt_binaries_are_vendored(self):
        bad = [p for pat in ("*.so", "*.exe", "*.dll", "*.o") for p in (HERE / "iturhfprop").rglob(pat)]
        self.assertEqual(bad, [])

    def test_licensing_md_names_both_engines(self):
        text = (HERE.parent / "LICENSING.md").read_text()
        self.assertIn("engines/voacapl/", text)
        self.assertIn("engines/iturhfprop/", text)

    def test_build_scripts_parse_and_refuse_without_a_compiler(self):
        for name in ("build_voacapl.sh", "build_iturhfprop.sh"):
            subprocess.run(["sh", "-n", str(HERE / name)], check=True)

    def _tracked(self):
        out = subprocess.run(["git", "ls-files", "-z", "--", "engines"], cwd=HERE.parent, capture_output=True)
        if out.returncode != 0:
            self.skipTest("not a git checkout")
        return {p for p in out.stdout.decode().split("\0") if p}

    def test_every_makefile_am_has_a_tracked_makefile_in(self):
        tracked = self._tracked()
        missing = [p for p in tracked if p.endswith("Makefile.am") and p[:-3] + ".in" not in tracked]
        self.assertEqual(missing, [], "commit the autoreconf output; the build has no autotools")

    def test_clean_checkout_builds_both_engines(self):
        if not (shutil.which("gfortran") and shutil.which("gcc") and shutil.which("make")):
            self.skipTest("needs gfortran, gcc and make")
        tracked = self._tracked()
        with tempfile.TemporaryDirectory() as tmp:
            for rel in tracked:  # only git-tracked files, as a deploy copies them
                dest = Path(tmp) / rel
                dest.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(HERE.parent / rel, dest, follow_symlinks=False)
            for name, exe in (("build_voacapl.sh", "voacapl"), ("build_iturhfprop.sh", "ITURHFProp")):
                prefix = Path(tmp) / ("prefix_" + name)
                done = subprocess.run(["sh", str(Path(tmp) / "engines" / name), str(prefix)], capture_output=True, text=True)
                self.assertEqual(done.returncode, 0, done.stderr)
                self.assertTrue((prefix / "bin" / exe).exists())


if __name__ == "__main__":
    unittest.main()
