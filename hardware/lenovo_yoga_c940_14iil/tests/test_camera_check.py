# SPDX-License-Identifier: GPL-3.0-or-later
"""check-features captures frames to test the camera: a closed shutter switch streams zero frames.

Run:  python3 -B -m unittest discover -s hardware/lenovo_yoga_c940_14iil/tests
"""
import os
import re
import subprocess
import tempfile
import unittest

PKG = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


class CameraCheckTests(unittest.TestCase):
    def setUp(self):
        with open(os.path.join(PKG, "scripts/check-features")) as f:
            self.script = f.read()

    def test_camera_branch_captures_frames_with_a_timeout(self):
        self.assertRegex(self.script, r"timeout 5 v4l2-ctl -d /dev/video0 --stream-mmap --stream-count=\d+ ")

    def test_messages(self):
        self.assertIn('ok "camera OK (frames received)"', self.script)
        self.assertIn(
            'fail "camera present but no frames: the camera shutter switch is closed; slide it to the other position"',
            self.script)

    def test_stays_read_only(self):
        self.assertIn("--stream-to=/dev/null", self.script)
        self.assertIsNone(re.search(r">\s*/(sys|dev/video)", self.script))

    def test_readme_and_changelog(self):
        with open(os.path.join(PKG, "README.md")) as f:
            self.assertIn("slide it to the other position", f.read())
        with open(os.path.join(PKG, "debian/changelog")) as f:
            self.assertTrue(f.read().startswith("lenovo-yoga-c940-14iil (1.2.9)"))

    def _camera_verdict(self, rc):
        """Runs the script's camera branch with /dev/video0 present and a stubbed `timeout` that exits `rc`."""
        lines = self.script.splitlines()
        start = lines.index("    if [ ! -c /dev/video0 ]; then")
        end = lines.index("    fi", start)
        block = "\n".join(lines[start:end + 1]).replace("[ ! -c /dev/video0 ]", "false")
        with tempfile.TemporaryDirectory() as stubs:
            for name, body in (("timeout", f"exit {rc}"), ("v4l2-ctl", "exit 0")):
                path = os.path.join(stubs, name)
                with open(path, "w") as f:
                    f.write("#!/bin/sh\n" + body + "\n")
                os.chmod(path, 0o755)
            prog = "ok() { echo \"OK $*\"; }\nwarn() { echo \"WARN $*\"; }\nfail() { echo \"FAIL $*\"; }\n" + block
            env = dict(os.environ, PATH=stubs + os.pathsep + os.environ.get("PATH", ""))
            return subprocess.run(["sh", "-c", prog], env=env, capture_output=True, text=True, check=True).stdout

    def test_frames_received_is_ok(self):
        self.assertTrue(self._camera_verdict(0).startswith("OK camera OK"))

    def test_a_stream_that_times_out_is_the_closed_shutter(self):
        self.assertIn("shutter switch is closed", self._camera_verdict(124))

    def test_a_stream_that_fails_at_once_is_not_blamed_on_the_shutter(self):
        # A camera in use by another program (a video call) makes v4l2-ctl fail at once with EBUSY: no shutter verdict.
        verdict = self._camera_verdict(1)
        self.assertTrue(verdict.startswith("FAIL "), verdict)
        self.assertNotIn("shutter", verdict)


if __name__ == "__main__":
    unittest.main()
