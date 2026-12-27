# SPDX-License-Identifier: GPL-2.0-or-later
"""Seeded fuzzing of the router's UDP 8444 gossip, both ways, with the stand-ins of test_hams_node_status:
- `serve` (what a request datagram reaches): random request text never hangs, never fails, answers only a well-formed
  "HAMS-GOSSIP N" with a held-newer list, and a reply is at most 60 lines and 60000 bytes made of chain lines only.
- `gossip` (what a neighbour's reply datagram reaches): random, truncated, oversized, unsigned, badly signed, tampered,
  out-of-order and replayed reply text never changes the held list; only a correctly signed document that lines up does.
- `listen` (real socat on loopback): a flood of request datagrams, including ones that never finish a line, leaves a bounded
  number of child processes."""

import base64
import json
import os
import random  # audit-ignore-weak-random: a seeded fuzzer must reproduce from its seed
import shutil
import socket
import subprocess
import time
import unittest

import test_hams_node_status as base

SEED = int(os.environ.get("HAMS_FUZZ_SEED", "8444"))
ROUNDS = int(os.environ.get("HAMS_FUZZ_ROUNDS", "150"))


def envelope(signer, doc):
    """(body, sig) base64 as hams.com signs a deprecation document."""
    payload = json.dumps(doc, separators=(",", ":"), sort_keys=True).encode()
    return (base64.b64encode(payload).decode(),
            base64.b64encode(b"Ed" + signer.keynum + signer.key.sign(payload)).decode())


class GossipFuzz(unittest.TestCase):
    """Uses the stand-in harness of test_hams_node_status (root, state, fake, env, signer) without re-running its tests."""

    def setUp(self):
        h = self.h = base.StatusTests("setUp")
        h.setUp()
        self.addCleanup(h.doCleanups)

    def __getattr__(self, name):
        if name == "h":
            raise AttributeError(name)
        return getattr(self.h, name)

    def chain(self, signer=None, deltas=3):
        signer = signer or self.signer
        lines = []
        b, s = envelope(signer, {"kind": "full", "seq": 1, "issued": "1999-01-01T00:00:00Z", "entries": [base.ENTRY_A]})
        lines.append("full 0 %s %s" % (b, s))
        for n in range(2, 2 + deltas):
            b, s = envelope(signer, {"kind": "delta", "from": n - 1, "seq": n, "add": [dict(base.ENTRY_B, key="K%d" % n + "A" * 40)], "remove": []})
            lines.append("delta %d %s %s" % (n - 1, b, s))
        return lines

    def hold(self, state, lines):
        (state / "deprecation_chain").write_text("\n".join(lines) + "\n")
        (state / "deprecation_seq").write_text("%d\n" % len(lines))

    def serve(self, data, timeout=20):
        return subprocess.run(["sh", str(base.SCRIPT), "-s", str(self.state), "serve"], input=data, env=self.env,
                              capture_output=True, timeout=timeout)

    def serve_with_cookie(self, data):
        first = self.serve(data).stdout.split()
        return self.serve(data.rstrip(b"\n") + b" " + first[1] + b"\n")

    def random_request(self, rng):
        pick = rng.randrange(8)
        if pick == 0:
            return bytes(rng.randrange(256) for _ in range(rng.randrange(0, 3000)))
        if pick == 1:
            return b"HAMS-GOSSIP " + str(rng.choice([0, 1, 2, 3, 4, 2**63, 2**64, 10**40, -1])).encode() + rng.choice([b"", b"\n", b"\r\n", b" extra\n", b"\x00\n"])
        if pick == 2:
            return b"HAMS-GOSSIP " + bytes(rng.randrange(32, 127) for _ in range(rng.randrange(0, 200))) + b"\n"
        if pick == 3:
            return b"HAMS-GOSSIP 0" * rng.randrange(1, 400)
        if pick == 4:
            return b"$(touch %s/pwned)`touch %s/pwned2`;\n" % ((str(self.root).encode(),) * 2)
        if pick == 5:
            return b"HAMS-GOSSIP 0\n" + b"A" * rng.randrange(0, 200000)
        if pick == 6:
            return b"hams-gossip 0\n"
        return b""

    def test_serve_survives_random_requests_and_stays_bounded(self):
        rng = random.Random(SEED)
        lines = self.chain(deltas=3)
        self.hold(self.state, lines)
        allowed = set(lines)
        for i in range(ROUNDS):
            req = self.random_request(rng)
            try:
                r = self.serve(req)
            except subprocess.TimeoutExpired:
                self.fail("serve hung on request #%d: %r" % (i, req[:80]))
            self.assertEqual(r.returncode, 0, (i, req[:80], r.stderr[-200:]))
            out = r.stdout.decode("latin-1")
            outlines = out.splitlines()
            self.assertLessEqual(len(outlines), 60)
            self.assertLessEqual(len(r.stdout), 60000 + max(len(x) for x in lines) + 1)
            for l in outlines:
                if l.startswith("HAMS-COOKIE "):
                    self.assertRegex(l, r"^HAMS-COOKIE [0-9a-f]{12}$")
                    continue
                self.assertIn(l, allowed, "reply line not from the chain, request %r" % req[:80])
            if out:
                words = req.decode("latin-1").split("\n")[0].split()
                self.assertEqual(words[0], "HAMS-GOSSIP", "answered something that is not a request: %r" % req[:80])
        self.assertFalse((self.root / "pwned").exists() or (self.root / "pwned2").exists())

    def test_serve_big_chain_reply_is_cut_at_60_lines_and_60000_bytes(self):
        big = self.chain(deltas=200)
        self.hold(self.state, big)
        (self.state / "deprecation_seq").write_text("201\n")
        r = self.serve_with_cookie(b"HAMS-GOSSIP 0\n")
        self.assertLessEqual(len(r.stdout.splitlines()), 60)
        self.assertLessEqual(len(r.stdout), 60000 + max(len(x) for x in big))

    def gossip_with(self, reply):
        """Run `gossip` against a stand-in neighbour that answers with `reply` (bytes)."""
        script = self.root / "bin" / "socat"
        script.write_text('#!/bin/sh\ncat "$FAKE/neighbour_reply"\n')
        (self.fake / "neighbour_reply").write_bytes(reply)
        (self.state / "gossip_neighbours").write_text("::1\n")
        return subprocess.run(["sh", str(base.SCRIPT), "-s", str(self.state), "-c", str(self.cron), "-i", "wgtest", "-d", str(self.initdir), "gossip"],
                              env=self.env, capture_output=True, timeout=60)

    def held(self):
        f = self.state / "deprecation_seq"
        return int(f.read_text()) if f.exists() else 0

    def test_gossip_never_accepts_unsigned_or_badly_signed_documents(self):
        rng = random.Random(SEED + 1)
        other = base.Signer()
        good = self.chain()
        evil = self.chain(signer=other)
        for i in range(ROUNDS):
            kind = rng.randrange(9)
            if kind == 0:
                reply = bytes(rng.randrange(256) for _ in range(rng.randrange(0, 5000)))
            elif kind == 1:
                reply = ("\n".join(evil) + "\n").encode()  # signed by the wrong key
            elif kind == 2:  # right key number, flipped signature byte
                parts = [l.split(" ") for l in good]
                for p in parts:
                    raw = bytearray(base64.b64decode(p[3]))
                    raw[rng.randrange(10, len(raw))] ^= 1 << rng.randrange(8)
                    p[3] = base64.b64encode(bytes(raw)).decode()
                reply = ("\n".join(" ".join(p) for p in parts) + "\n").encode()
            elif kind == 3:  # body swapped under a valid signature
                parts = [l.split(" ") for l in good]
                b2, _ = envelope(self.signer, {"kind": "full", "seq": 99, "issued": "x", "entries": []})
                for p in parts:
                    p[2] = b2
                reply = ("\n".join(" ".join(p) for p in parts) + "\n").encode()
            elif kind == 4:  # a header claiming full/delta with junk
                reply = b"full 0 " + bytes(rng.choice(b"ABCxyz+/=0123") for _ in range(rng.randrange(1, 400))) + b" " + bytes(rng.choice(b"ABCxyz+/=") for _ in range(rng.randrange(1, 200))) + b"\n"
            elif kind == 5:
                reply = ("\n".join(good[1:]) + "\n").encode()  # deltas without their full list: gap
            elif kind == 6:
                reply = b"full 0 " + b"A" * 3_000_000 + b" " + b"B" * 100 + b"\n"
            elif kind == 7:
                reply = (good[0] + "\n") * 5000
                reply = reply.encode()
                reply = reply[: rng.randrange(1, len(good[0]) - 1)]  # cut inside the first line
            else:
                reply = b"\n" * rng.randrange(0, 100000)
            r = self.gossip_with(reply)
            self.assertEqual(r.returncode, 0, (i, kind, r.stderr[-300:]))
            self.assertEqual(self.held(), 0, "an unsigned or badly signed list was accepted (round %d kind %d)" % (i, kind))
            self.assertFalse((self.fake / "actions").exists(), "enforcement ran on a bad document")

    def test_gossip_takes_only_signed_documents_that_line_up_and_not_replays(self):
        good = self.chain(deltas=2)
        self.assertEqual(self.gossip_with(("\n".join(good) + "\n").encode()).returncode, 0)
        self.assertEqual(self.held(), 3)
        before = (self.state / "deprecation_chain").read_text()
        for replay in (good[0], good[1], "\n".join(good)):  # an old full list and old deltas replayed
            self.gossip_with((replay + "\n").encode())
            self.assertEqual(self.held(), 3)
            self.assertEqual((self.state / "deprecation_chain").read_text(), before)

    def test_listen_bounds_child_processes_under_a_datagram_flood(self):
        self.assertTrue(shutil.which("socat"), "socat is needed for the listener test")
        (self.root / "bin" / "socat").unlink()
        self.hold(self.state, self.chain())
        s = socket.socket(socket.AF_INET6, socket.SOCK_DGRAM)
        s.bind(("::1", 0))
        port = s.getsockname()[1]
        s.close()
        env = dict(self.env, PATH=os.environ["PATH"])
        p = subprocess.Popen(["sh", str(base.SCRIPT), "-s", str(self.state), "-p", str(port), "listen"], env=env,
                             stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)
        self.addCleanup(p.wait)
        self.addCleanup(p.terminate)
        time.sleep(1)
        senders = []
        for i in range(400):  # 400 sources; a request that never ends its line keeps its child until socat's own timeout
            c = socket.socket(socket.AF_INET6, socket.SOCK_DGRAM)
            c.sendto(b"HAMS-GOSSIP 0", ("::1", port))
            senders.append(c)
        self.addCleanup(lambda: [c.close() for c in senders])
        time.sleep(2)
        out = subprocess.run(["ps", "--ppid", str(p.pid), "-o", "pid="], capture_output=True, text=True).stdout.split()
        self.assertLessEqual(len(out), 64, "%d socat children after a flood of 400 datagrams" % len(out))


if __name__ == "__main__":
    unittest.main()
