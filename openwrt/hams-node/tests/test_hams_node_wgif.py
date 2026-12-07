# SPDX-License-Identifier: GPL-2.0-or-later
"""Tests for hams-node-wgif and its call sites: stand-ins for ip, wg and uci record every call."""

import os
import pathlib
import subprocess
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
FILES = HERE.parent / "files"
SCRIPT = FILES / "usr" / "sbin" / "hams-node-wgif"
UCI = '#!/bin/sh\n[ "$1" = -q ] && shift\n[ "$1" = get ] && cat "$FAKE/uci/$2" 2>/dev/null\nexit 0\n'
IP = '#!/bin/sh\necho "ip $*" >> "$FAKE/calls"\nif [ "$1 $2" = "link show" ]; then [ -e "$FAKE/link" ]; fi\n'
WG = '#!/bin/sh\necho "wg $*" >> "$FAKE/calls"\n'


class WgifTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = pathlib.Path(tmp.name)
        self.fake = root / "fake"
        (self.fake / "uci").mkdir(parents=True)
        self.state = root / "state"
        self.state.mkdir()
        bindir = root / "bin"
        bindir.mkdir()
        for name, body in {"uci": UCI, "ip": IP, "wg": WG}.items():
            (bindir / name).write_text(body)
            (bindir / name).chmod(0o755)
        self.env = dict(os.environ, FAKE=str(self.fake), PATH="%s:%s" % (bindir, os.environ["PATH"]))

    def enrol(self):
        (self.state / "wg.key").write_text("KEY\n")
        (self.fake / "uci" / "hams_node.main.prefix60").write_text("fd64:fe20:df40:20::/60\n")
        (self.fake / "uci" / "hams_node_ondemand.main.ham_prefix").write_text("fd64:fe20:df00::/40\n")

    def run_it(self):
        result = subprocess.run(["sh", str(SCRIPT), "-s", str(self.state)], env=self.env, capture_output=True, text=True)
        calls = (self.fake / "calls").read_text().splitlines() if (self.fake / "calls").exists() else []
        return result, calls

    def test_not_enrolled_does_nothing(self):
        result, calls = self.run_it()
        self.assertEqual((result.returncode, calls), (0, []))

    def test_creates_interface(self):
        self.enrol()
        result, calls = self.run_it()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("ip link add wg-hams type wireguard", calls)
        self.assertIn("wg set wg-hams private-key %s/wg.key listen-port 51820" % self.state, calls)
        self.assertIn("ip link set wg-hams up", calls)
        self.assertIn("ip -6 addr replace fd64:fe20:df40:20::1/128 dev wg-hams", calls)
        self.assertIn("ip -6 route replace fd64:fe20:df00::/40 dev wg-hams", calls)

    def test_existing_interface_is_kept(self):
        self.enrol()
        (self.fake / "link").write_text("")
        result, calls = self.run_it()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn("ip link add wg-hams type wireguard", calls)
        self.assertTrue(any(c.startswith("wg set wg-hams private-key") for c in calls))

    def test_boot_and_enrol_call_it(self):
        self.assertIn("hams-node-wgif", (FILES / "etc" / "init.d" / "hams-node").read_text())
        self.assertIn("hams-node-wgif", (FILES / "usr" / "sbin" / "hams-node-enroll").read_text())
        self.assertIn("hams-node-wgif", (HERE.parent / "pkg" / "hams-node.mk").read_text())


if __name__ == "__main__":
    unittest.main()
