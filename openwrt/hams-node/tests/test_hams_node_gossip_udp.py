# SPDX-License-Identifier: GPL-2.0-or-later
"""Two routers exchange the signed deprecation list over UDP 8444 only (real socat on loopback, a port above 1024 stands in for 8444): router A
listens, router B asks and applies. Nothing is opened on TCP."""

import shutil
import socket
import subprocess
import time
import unittest
from pathlib import Path

import test_hams_node_status as base


@unittest.skipUnless(shutil.which("socat"), "socat is not installed")
class GossipOverUdpTests(unittest.TestCase):
    def setUp(self):
        h = self.h = base.StatusTests("setUp")
        h.setUp()
        self.addCleanup(h.doCleanups)
        # a real socat between the two routers; the other stand-ins stay
        (h.root / "bin" / "socat").unlink()
        s = socket.socket(socket.AF_INET6, socket.SOCK_DGRAM)
        s.bind(("::1", 0))
        self.port = s.getsockname()[1]
        s.close()

    def test_two_routers_exchange_the_list_over_udp_only(self):
        h = self.h
        a = h.neighbour((h.status(list_seq=2), h.full(2, base.ENTRY_A)))
        listener = subprocess.Popen(["sh", str(base.SCRIPT), "-s", str(a), "-p", str(self.port), "listen"], env=h.env,
                                    stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.addCleanup(listener.wait)
        self.addCleanup(listener.terminate)
        deadline = time.monotonic() + 30
        while f":{self.port:04X} " not in Path("/proc/net/udp6").read_text():  # a fixed sleep was too short on a loaded box
            self.assertIsNone(listener.poll(), "the listener exited")
            self.assertLess(time.monotonic(), deadline, "the listener never bound its UDP port")
            time.sleep(0.05)
        (h.state / "gossip_neighbours").write_text("::1\n")
        self.assertTrue((a / "deprecation_chain").read_text(), "A holds a signed chain to hand over")
        seq = h.state / "deprecation_seq"
        deadline = time.monotonic() + 60
        # One exchange is bounded by socat's 5 s of silence and gives up quietly (cron asks again two minutes later), which a loaded box
        # passes: ask again, as cron would.
        while True:
            r = subprocess.run(["sh", str(base.SCRIPT), "-s", str(h.state), "-c", str(h.cron), "-i", "wgtest", "-d", str(h.initdir), "-p",
                                str(self.port), "gossip"], env=h.env, capture_output=True, text=True, timeout=60)
            self.assertEqual(r.returncode, 0, r.stderr)
            if seq.exists() or time.monotonic() >= deadline:
                break
        self.assertTrue(seq.exists(), "B got nothing from A over UDP: " + r.stderr)
        self.assertEqual(seq.read_text().strip(), "2", "B got A's signed list over UDP")
        # TCP: nothing is listening on the gossip port or on 5710
        for port in (self.port, 5710):
            with socket.socket(socket.AF_INET6) as t:
                t.settimeout(2)
                self.assertNotEqual(t.connect_ex(("::1", port)), 0)


if __name__ == "__main__":
    unittest.main()
