# SPDX-License-Identifier: GPL-3.0-or-later
"""check-features captures frames to test the camera: a closed shutter switch streams zero frames.

Run:  python3 -B -m unittest discover -s hardware/lenovo_yoga_c940_14iil/tests
"""
import os
import re
import unittest

PKG = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


class TestCameraCheck(unittest.TestCase):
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
            self.assertTrue(f.read().startswith("lenovo-yoga-c940-14iil (1.2.1)"))


if __name__ == "__main__":
    unittest.main()
