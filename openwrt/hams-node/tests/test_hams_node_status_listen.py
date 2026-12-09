# SPDX-License-Identifier: GPL-2.0-or-later
"""hams-node-status listen: the gossip listener on UDP 8444 (socat) hands each request datagram to `serve`."""

import os
import pathlib
import subprocess
import tempfile
import unittest

SCRIPT = pathlib.Path(__file__).resolve().parent.parent / "files" / "usr" / "sbin" / "hams-node-status"


class ListenTests(unittest.TestCase):
    def test_socat_listens_on_udp_8444_and_runs_serve(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            (root / "socat").write_text('#!/bin/sh\nfor a in "$@"; do echo "$a"; done > "%s/args"\n' % root)
            (root / "socat").chmod(0o755)
            env = dict(os.environ, PATH="%s:%s" % (root, os.environ["PATH"]))
            subprocess.run(["sh", str(SCRIPT), "-s", str(root / "state"), "listen"], env=env, check=True, capture_output=True, timeout=30)
            args = (root / "args").read_text().splitlines()
            self.assertEqual(args[:3], ["-T10", "-b", "65536"])
            self.assertEqual(args[3], "UDP6-RECVFROM:8444,fork,reuseaddr", "the broadcast port, UDP only; nothing listens on tcp 5710")
            self.assertEqual(args[4], "EXEC:%s -s %s serve" % (SCRIPT, root / "state"))


if __name__ == "__main__":
    unittest.main()
