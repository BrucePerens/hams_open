# SPDX-License-Identifier: GPL-2.0-or-later
"""hams-ssh-fetch: fills the certificate cache (anchors, intermediates, CRLs, certificates) from www.ham; a failed or garbled fetch keeps the last good files."""

import hashlib
import pathlib
import random  # audit-ignore-weak-random: seeded, reproducible fuzz input, not security
import struct
import subprocess
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import test_throwaway_ca as throwaway_ca  # noqa: E402

SCRIPT = HERE.parent / "hams-ssh-fetch"
CERTS = HERE.parent / "hams-ssh-certs"
# fake uclient-fetch: `fetch -q -O OUT URL` copies $SERVER/<url path with / as _> to OUT, fails when there is no such file
FAKE_FETCH = '#!/bin/sh\nf="$SERVER/$(echo "$4" | sed "s|^[a-z]*://[^/]*/||; s|/|_|g")"\n[ -f "$f" ] && cp "$f" "$3"\n'


def channel_id(name):
    return hashlib.sha256(b"hams-bcast-v1\0hams.com\0" + name.encode()).digest()[:16].hex()


def head(name, seq):
    """The wire head of hams.com/<name> version <seq> as ham_net_bcast bcast_lib.encode writes it (the fields after the version are not read by the fetch)."""
    def s(t):
        return struct.pack(">H", len(t)) + t.encode()

    return bytes.fromhex(channel_id(name)) + s("hams.com") + s(name) + struct.pack(">QQ", seq, 1) + s("hams.com") + bytes(32) + b"\0" + bytes(32) + s("sig") + struct.pack(">I", 0)


class Fetch(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = pathlib.Path(tmp.name)
        self.ca = throwaway_ca.ThrowawayCA(self.root / "ca")
        self.relay_ca = throwaway_ca.ThrowawayCA(self.root / "relay")
        self.server = self.root / "server"
        self.server.mkdir()
        self.fake = self.root / "fetch"
        self.fake.write_text(FAKE_FETCH)
        self.fake.chmod(0o755)
        self.bundle = self.root / "member-ca.pem"
        self.bundle.write_text(self.ca.intermediates.read_text() + self.ca.anchors.read_text())
        self.state = self.root / "state"
        self.cache = self.state / "certs"
        self.cache.mkdir(parents=True)
        self.publish("crl-identity", self.ca.crl())
        self.publish("crl-relay", self.relay_ca.crl())
        self.node, _ = self.ca.issue("node", callsign="K6BP", eku="serverAuth", san="DNS:node.ham")
        (self.server / "node.pem").write_bytes(self.node.read_bytes())

    def publish(self, name, crl_pem, seq=7):
        """The files www.ham serves for the channel: /bcast/ID/head and /bcast/ID/N (the only paths its allow-list passes)."""
        (self.server / f"bcast_{channel_id(name)}_head").write_bytes(head(name, seq))
        subprocess.run(["openssl", "crl", "-in", str(crl_pem), "-outform", "DER", "-out", str(self.server / f"bcast_{channel_id(name)}_{seq}")], check=True)

    def fetch(self, *urls):
        args = ["sh", str(SCRIPT), "-m", str(self.bundle), "-u", "http://www.ham", "-a", str(self.state / "anchors.pem"), "-i", str(self.state / "intermediates.pem"),
                "-r", str(self.state / "crl.pem"), "-c", str(self.cache), *urls]
        return subprocess.run(args, capture_output=True, text=True, env={"PATH": "/usr/bin:/bin", "HAMS_SSH_FETCH": str(self.fake), "SERVER": str(self.server)})

    def test_fills_every_cache_file_and_the_certs_script_accepts_the_result(self):
        self.assertEqual(self.fetch("http://www.ham/node.pem").returncode, 0)
        self.assertEqual((self.state / "anchors.pem").read_text(), self.ca.anchors.read_text())
        self.assertEqual((self.state / "intermediates.pem").read_text(), self.ca.intermediates.read_text())
        self.assertEqual((self.state / "crl.pem").read_text().count("BEGIN X509 CRL"), 2)
        self.assertTrue((self.cache / "node.1.pem").is_file())
        known = self.root / "known_hosts"
        done = subprocess.run(["sh", str(CERTS), "-a", str(self.state / "anchors.pem"), "-i", str(self.state / "intermediates.pem"), "-r", str(self.state / "crl.pem"), "-c", str(self.cache), "-k", str(known), "client"], capture_output=True, text=True)
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertTrue(known.read_text().startswith("node.ham ecdsa-sha2-nistp256 "))

    def snapshot(self):
        return {p.name: p.read_bytes() for p in [*self.state.iterdir(), *self.cache.iterdir()] if p.is_file()}

    def test_an_unreachable_server_keeps_the_last_good_cache(self):
        self.fetch("http://www.ham/node.pem")
        good = self.snapshot()
        for f in self.server.iterdir():
            f.unlink()
        self.assertEqual(self.fetch("http://www.ham/node.pem").returncode, 0)
        self.assertEqual(self.snapshot(), good)

    def test_empty_or_garbled_downloads_keep_the_last_good_cache(self):
        self.fetch("http://www.ham/node.pem")
        good = self.snapshot()
        for f in self.server.iterdir():
            f.write_text("")
        self.fetch("http://www.ham/node.pem")
        self.assertEqual(self.snapshot(), good)
        for f in self.server.iterdir():
            f.write_text("<html>502 Bad Gateway</html>")
        self.fetch("http://www.ham/node.pem")
        self.assertEqual(self.snapshot(), good)

    def test_one_crl_failing_keeps_its_old_copy_and_updates_the_other(self):
        self.fetch()
        (self.server / f"bcast_{channel_id('crl-relay')}_head").unlink()
        self.publish("crl-identity", self.ca.crl("crl2.pem"), seq=8)
        self.fetch()
        self.assertEqual((self.state / "crl.pem").read_text().count("BEGIN X509 CRL"), 2)

    def test_a_bare_callsign_is_fetched_from_the_ssh_certs_route_and_a_file_of_several_certificates_is_split(self):
        phone, _ = self.ca.issue("phone", callsign="K6BP")
        laptop, _ = self.ca.issue("laptop", callsign="K6BP")
        (self.server / "ssh-certs_K6BP.pem").write_text(phone.read_text() + laptop.read_text())
        done = self.fetch("K6BP")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(sorted(p.name for p in self.cache.iterdir()), ["K6BP.1.pem", "K6BP.2.pem"])
        self.assertEqual((self.cache / "K6BP.2.pem").read_text(), laptop.read_text())
        # the callsign now has one certificate: the old second file goes, a failed download keeps what is there
        (self.server / "ssh-certs_K6BP.pem").write_text(phone.read_text())
        self.fetch("K6BP")
        self.assertEqual(sorted(p.name for p in self.cache.iterdir()), ["K6BP.1.pem"])
        (self.server / "ssh-certs_K6BP.pem").unlink()
        self.fetch("K6BP")
        self.assertEqual(sorted(p.name for p in self.cache.iterdir()), ["K6BP.1.pem"])

    def test_a_slash_callsign_is_fetched_and_cached_under_an_underscore_name(self):
        portable, _ = self.ca.issue("portable", callsign="K6BP/7")
        (self.server / "ssh-certs_K6BP_7.pem").write_bytes(portable.read_bytes())
        done = self.fetch("K6BP/7", "K6BP//7", "../K6BP", "K6BP/7/8/9")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(sorted(p.name for p in self.cache.iterdir()), ["K6BP_7.1.pem"])

    def test_fuzzed_responses_never_change_the_cache(self):
        """Random truncations, byte flips, wrong types and oversized bodies for every file keep the last good cache, nothing vanishes and nothing becomes empty."""
        rng = random.Random(4113)
        self.fetch("http://www.ham/node.pem", "K6BP")
        originals = {f.name: f.read_bytes() for f in self.server.iterdir()}
        bodies = [b"", b"\0" * 64, b"-----BEGIN CERTIFICATE-----\n", b"-----BEGIN X509 CRL-----\nAAAA\n-----END X509 CRL-----\n", b"x" * 1_000_000]
        for _ in range(12):
            good = self.snapshot()
            for name, data in originals.items():
                mode = rng.randrange(4)
                if mode == 0:
                    body = data[: rng.randrange(len(data))]
                elif mode == 1:
                    b = bytearray(data)
                    for _ in range(rng.randrange(1, 8)):
                        b[rng.randrange(len(b))] ^= 1 << rng.randrange(8)
                    body = bytes(b)
                elif mode == 2:
                    body = rng.choice(bodies)
                else:
                    body = bytes(rng.randrange(256) for _ in range(rng.randrange(1, 400)))
                (self.server / name).write_bytes(body)
            done = self.fetch("http://www.ham/node.pem", "K6BP")
            self.assertEqual(done.returncode, 0, done.stderr)
            now = self.snapshot()
            self.assertEqual(set(now), set(good))
            for fname, body in now.items():
                self.assertTrue(body, fname)

    def test_head_with_a_huge_or_short_version_keeps_the_last_crl(self):
        self.fetch()
        good = self.snapshot()
        name = "crl-identity"
        for seq in (2**64 - 1, 2**63, 0):
            (self.server / f"bcast_{channel_id(name)}_head").write_bytes(head(name, seq))
            done = self.fetch()
            self.assertEqual((done.returncode, self.snapshot()), (0, good))
        (self.server / f"bcast_{channel_id(name)}_head").write_bytes(head(name, 7)[:-30])
        self.fetch()
        self.assertEqual(self.snapshot(), good)

    def test_http_errors_with_a_body_keep_the_last_good_cache(self):
        """A 404 or 500 page that a fetcher writes to the output file (HTML, JSON, a PEM-looking error) is not a certificate or a CRL."""
        self.fetch("http://www.ham/node.pem", "K6BP")
        good = self.snapshot()
        for body in ("<html>404 Not Found</html>", '{"error": "not found"}', "-----BEGIN CERTIFICATE-----\nnot base64\n-----END CERTIFICATE-----\n"):
            for f in self.server.iterdir():
                f.write_text(body)
            self.fetch("http://www.ham/node.pem", "K6BP")
            self.assertEqual(self.snapshot(), good)


if __name__ == "__main__":
    unittest.main()
