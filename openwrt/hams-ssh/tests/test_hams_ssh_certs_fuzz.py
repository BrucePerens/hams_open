# SPDX-License-Identifier: GPL-2.0-or-later
"""Hostile input to `hams-ssh-certs peer` (the certificate chain a peer sends before its SSH version string): truncated, oversized, garbage, non-DER,
huge-count and slow-drip chains, and chains whose first certificate does not hold the key offered. Every run must end quickly, and exit 0 only when the
first presented certificate really is a valid certificate whose key is the one offered. Seeded, bounded: HAMS_FUZZ_CASES (default 40), HAMS_FUZZ_SEED."""

import base64
import os
import pathlib
import random  # audit-ignore-weak-random: seeded, reproducible test mutations, nothing secret
import re
import subprocess
import sys
import tempfile
import time
import unittest

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import test_hams_ssh_certs as base  # noqa: E402
import test_throwaway_ca as throwaway_ca  # noqa: E402

CASES = int(os.environ.get("HAMS_FUZZ_CASES", "40"))
SEED = int(os.environ.get("HAMS_FUZZ_SEED", "4165"))
LIMIT = 60  # seconds a single run may take; a hang fails the test


def der_of(pem):
    return base64.b64decode("".join(l for l in pem.splitlines() if not l.startswith("-----")))


class ChainFuzz(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = pathlib.Path(self.tmp.name)
        self.ca = throwaway_ca.ThrowawayCA(self.root / "ca")
        self.crl = self.ca.crl()
        self.passwd = self.root / "passwd"
        self.passwd.write_text("k6bp:x:1000:1000::/home/k6bp:/bin/sh\n")
        self.good, _ = self.ca.issue("good", callsign="K6BP")
        self.good_pem = self.good.read_text()
        self.other, _ = self.ca.issue("other", callsign="K6BP")
        self.inter_pem = self.ca.intermediates.read_text()
        self.rng = random.Random(SEED)

    def run_peer(self, data, offered=None, name="k6bp"):
        """The checker on `data` (bytes) with the key of `offered` (default: the good certificate)."""
        args = ["sh", str(base.SCRIPT), "-a", str(self.ca.anchors), "-r", str(self.crl), "-p", str(self.passwd), "-i", str(self.ca.intermediates),
                "peer", "server", name, *base.key_hex(offered or self.good)]
        start = time.monotonic()
        result = subprocess.run(args, input=data, capture_output=True, timeout=LIMIT)
        self.assertLess(time.monotonic() - start, LIMIT)
        return result

    def mutate(self, data):
        data = bytearray(data)
        kind = self.rng.randrange(6)
        if kind == 0 and data:  # flip bits
            for _ in range(self.rng.randrange(1, 6)):
                data[self.rng.randrange(len(data))] ^= 1 << self.rng.randrange(8)
        elif kind == 1:  # truncate
            data = data[: self.rng.randrange(len(data) + 1)]
        elif kind == 2:  # insert garbage
            at = self.rng.randrange(len(data) + 1)
            data[at:at] = bytes(self.rng.randrange(256) for _ in range(self.rng.randrange(1, 200)))
        elif kind == 3:  # delete a span
            a = self.rng.randrange(len(data) + 1)
            del data[a : a + self.rng.randrange(1, 100)]
        elif kind == 4:  # duplicate a span (repeats of BEGIN lines)
            a = self.rng.randrange(len(data) + 1)
            data[a:a] = data[a : a + self.rng.randrange(1, 400)] * self.rng.randrange(1, 20)
        else:  # NULs and CRs
            at = self.rng.randrange(len(data) + 1)
            data[at:at] = self.rng.choice([b"\0", b"\r\n", b"\r", b"\xff" * 8])
        return bytes(data)

    def test_random_mutations_never_hang_and_accept_only_a_certificate_with_the_offered_key(self):
        corpus = [self.good_pem.encode(), (self.good_pem + self.inter_pem).encode(), (self.inter_pem + self.good_pem).encode()]
        good_der = der_of(self.good_pem)
        for case in range(CASES):
            data = self.mutate(self.rng.choice(corpus))
            result = self.run_peer(data)
            if result.returncode == 0:
                # whatever got through: the text must still begin (after any junk) with the good certificate, byte for byte
                m = re.search(rb"-----BEGIN CERTIFICATE-----\n?(.*?)-----END CERTIFICATE-----", data, re.S)
                self.assertIsNotNone(m, f"case {case}: accepted with no certificate: {data!r}")
                # openssl reads one DER certificate and ignores bytes after it, so the good certificate may be followed by junk, never changed
                try:
                    body = base64.b64decode(b"".join(m.group(1).split()))
                except ValueError:
                    body = b""
                self.assertTrue(body.startswith(good_der), f"case {case}: {data!r}")
            else:
                self.assertIn(result.returncode, (1, 2), result.stderr)

    def test_oversized_garbage_and_non_der_chains_are_refused_quickly(self):
        junk = base64.b64encode(os.urandom(300)).decode()
        cases = {
            "empty": b"",
            "binary": os.urandom(20000),
            "no end line": b"-----BEGIN CERTIFICATE-----\n" + junk.encode() + b"\n",
            "non-DER body": b"-----BEGIN CERTIFICATE-----\n" + junk.encode() + b"\n-----END CERTIFICATE-----\n",
            "huge cert count": (b"-----BEGIN CERTIFICATE-----\n" + junk.encode() + b"\n-----END CERTIFICATE-----\n") * 600,
            "begin lines only": b"-----BEGIN CERTIFICATE-----\n" * 100000,
            "one huge line": b"-----BEGIN CERTIFICATE-----\n" + b"A" * 5_000_000 + b"\n-----END CERTIFICATE-----\n",
            "good cert after 20 KB of junk": os.urandom(20000) + self.good_pem.encode(),
            "good cert after non-DER first": b"-----BEGIN CERTIFICATE-----\n" + junk.encode() + b"\n-----END CERTIFICATE-----\n" + self.good_pem.encode(),
        }
        for label, data in cases.items():
            with self.subTest(label):
                self.assertNotEqual(self.run_peer(data).returncode, 0)

    def test_a_chain_whose_first_certificate_is_not_the_key_offered_is_refused(self):
        # a valid chain presented, but the handshake key belongs to another certificate; also the valid certificate buried second
        self.assertNotEqual(self.run_peer(self.good_pem.encode(), offered=self.other).returncode, 0)
        self.assertNotEqual(self.run_peer((self.other.read_text() + self.good_pem).encode()).returncode, 0)
        self.assertEqual(self.run_peer(self.good_pem.encode()).returncode, 0)

    def test_a_peer_that_never_finishes_sending_does_not_hang_the_checker_forever(self):
        # the pipe is held open and nothing more comes: the checker reads at most its cap, so it must not wait for end of file once it has it
        args = ["sh", str(base.SCRIPT), "-a", str(self.ca.anchors), "-r", str(self.crl), "-p", str(self.passwd),
                "peer", "server", "k6bp", *base.key_hex(self.good)]
        proc = subprocess.Popen(args, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        proc.stdin.write(b"x" * 16384)
        proc.stdin.flush()
        try:
            proc.wait(timeout=20)
        finally:
            if proc.poll() is None:
                proc.stdin.close()
                proc.wait(timeout=20)
        self.assertNotEqual(proc.returncode, 0)


if __name__ == "__main__":
    unittest.main()
