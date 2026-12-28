# SPDX-License-Identifier: GPL-2.0-or-later
import os
import pathlib
import subprocess
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parents[1]


class RunBuildRepo(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        d = self.d = pathlib.Path(self.tmp.name)
        origin = d / "origin"
        (origin / "openwrt/repo").mkdir(parents=True)
        # a stand-in build_repo.py that records its arguments and writes one file into --out
        (origin / "openwrt/repo/build_repo.py").write_text(
            "import sys, pathlib\na = sys.argv\no = pathlib.Path(a[a.index('--out') + 1]); o.mkdir(parents=True, exist_ok=True)\n"
            "(o / 'index.json').write_text(' '.join(a))\n"
            "import os; (o / 'res_options').write_text(os.environ.get('RES_OPTIONS', ''))\n")
        (origin / "openwrt/repo/wrt.sh").write_text("#!/bin/sh\n")
        g = ["git", "-C", str(origin)]
        subprocess.run(g[:3] + ["init", "-q", "-b", "main"], check=True)
        subprocess.run(g + ["add", "-A"], check=True)
        subprocess.run(g + ["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "x"], check=True)
        (d / "apk.pem").write_text("k")
        (d / "u.sec").write_text("k")
        self.env = dict(os.environ, HAMS_WRT_ENV=str(d / "none.env"), HAMS_WRT_BASE=str(d / "base"), HAMS_WRT_URL=str(origin),
                        HAMS_WRT_APK_KEY=str(d / "apk.pem"), HAMS_WRT_USIGN_KEY=str(d / "u.sec"))
        self.env.pop("HAMS_WRT_RSYNC", None)

    def tearDown(self):
        self.tmp.cleanup()

    def run_it(self, **extra):
        return subprocess.run(["sh", str(HERE / "run_build_repo.sh")], env=dict(self.env, **extra), text=True, capture_output=True)

    def test_clones_builds_and_installs_wrt_sh(self):
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stderr)
        out = self.d / "base/out"
        self.assertIn("--apk-key " + str(self.d / "apk.pem"), (out / "index.json").read_text())
        self.assertTrue((out / "wrt.sh").exists())
        self.assertEqual(self.run_it().returncode, 0)  # second run takes the fetch path

    def test_the_build_gets_a_short_resolver_timeout(self):
        self.env.pop("RES_OPTIONS", None)
        self.assertEqual(self.run_it().returncode, 0)
        self.assertEqual((self.d / "base/out/res_options").read_text(), "timeout:1 attempts:3")
        self.assertEqual(self.run_it(RES_OPTIONS="timeout:2").returncode, 0)
        self.assertEqual((self.d / "base/out/res_options").read_text(), "timeout:2")

    def test_missing_key_refuses_before_building(self):
        r = self.run_it(HAMS_WRT_APK_KEY=str(self.d / "absent.pem"))
        self.assertEqual(r.returncode, 1)
        self.assertIn("signing keys missing", r.stderr)
        self.assertFalse((self.d / "base/out").exists())

    def test_rsync_destination_gets_the_output(self):
        dest = self.d / "web/"
        self.assertEqual(self.run_it(HAMS_WRT_RSYNC=str(dest) + "/").returncode, 0)
        self.assertTrue((dest / "wrt.sh").exists())
        self.assertTrue((dest / "index.json").exists())


if __name__ == "__main__":
    unittest.main()
