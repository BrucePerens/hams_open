# SPDX-License-Identifier: GPL-2.0-or-later
"""hams-ssh-certs: which cached certificates reach authorized_keys (server side) and known_hosts (client side). Throwaway CA, openssl command line only."""

import datetime
import pathlib
import resource
import signal
import subprocess
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import test_throwaway_ca as throwaway_ca  # noqa: E402

SCRIPT = HERE.parent / "hams-ssh-certs"
NOW = datetime.datetime.now(datetime.timezone.utc)
DAY = datetime.timedelta(days=1)


def blob_of(cert):
    """The OpenSSH public key line of the certificate's key, by ssh-keygen (an independent conversion)."""
    pub = subprocess.run(["openssl", "x509", "-in", str(cert), "-noout", "-pubkey"], check=True, capture_output=True, text=True).stdout
    path = pathlib.Path(str(cert) + ".pub.pem")
    path.write_text(pub)
    return subprocess.run(["ssh-keygen", "-i", "-m", "PKCS8", "-f", str(path)], check=True, capture_output=True, text=True).stdout.split()[:2]


class CertScript(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = pathlib.Path(self.tmp.name)
        self.ca = throwaway_ca.ThrowawayCA(self.root / "ca")
        self.cache = self.root / "cache"
        self.cache.mkdir()
        self.homes = self.root / "home"
        accounts = ("k6bp", "w1aw", "n0abc", "k6bp_7", "ve3_k6bp", "ve3_k6bp_p")
        self.passwd = self.root / "passwd"
        self.passwd.write_text("".join(f"{a}:x:1000:1000::{self.homes / a}:/bin/sh\n" for a in accounts))
        for a in accounts:
            (self.homes / a).mkdir(parents=True)
        self.crl = self.ca.crl()

    def tearDown(self):
        self.tmp.cleanup()

    def cache_cert(self, cert):
        (self.cache / cert.name).write_bytes(cert.read_bytes())

    def run_script(self, mode, crl=None, extra=()):
        args = ["sh", str(SCRIPT), "-a", str(self.ca.anchors), "-i", str(self.ca.intermediates), "-r", str(crl or self.crl), "-c", str(self.cache), "-p", str(self.passwd), *extra, mode]
        return subprocess.run(args, capture_output=True, text=True)

    def keys(self, account):
        path = self.homes / account / ".ssh" / "authorized_keys"
        return [line for line in path.read_text().splitlines() if not line.startswith("#")] if path.exists() else []

    def known(self):
        path = self.root / "known_hosts"
        return path.read_text().splitlines() if path.exists() else []

    def server(self, **kw):
        return self.run_script("server", **kw)

    def client(self, **kw):
        return self.run_script("client", extra=("-k", str(self.root / "known_hosts")), **kw)

    def test_licensed_member_gets_a_key_line_with_the_certificates_key(self):
        cert, _ = self.ca.issue("k6bp", callsign="K6BP")
        self.cache_cert(cert)
        self.server()
        (line,) = self.keys("k6bp")
        self.assertIn("no-port-forwarding,no-agent-forwarding,no-X11-forwarding", line)
        self.assertEqual(line.split()[1:3], blob_of(cert))

    def test_slash_callsigns_log_in_as_the_account_with_underscores(self):
        """HAM-0008: up to three parts joined by "/", each 1 to 8 capital letters and digits; a slash cannot be in a user name, so it becomes "_"."""
        for call, account in (("K6BP/7", "k6bp_7"), ("VE3/K6BP", "ve3_k6bp"), ("VE3/K6BP/P", "ve3_k6bp_p")):
            cert, _ = self.ca.issue(account, callsign=call)
            self.cache_cert(cert)
        result = self.server()
        for call, account in (("K6BP/7", "k6bp_7"), ("VE3/K6BP", "ve3_k6bp"), ("VE3/K6BP/P", "ve3_k6bp_p")):
            (line,) = self.keys(account)
            self.assertTrue(line.endswith(" " + call), (line, result.stderr))
        self.assertEqual(self.keys("k6bp"), [])

    def test_callsigns_outside_the_profile_get_no_line(self):
        """Shell, path and option characters, empty parts, a fourth part, a part over 8 characters: all refused before any account or file name is made."""
        bad = ["K6BP/", "/K6BP", "K6BP//7", "A1/B2/C3/D4", "K6BP/ABCDEFGHI", "K6BP/../x", "../K6BP", "K6BP 7", "K6BP`id`", "K6BP|7", "K6BP&7", "-K6BP", "K6BP*", "K6BP\\7", "k6bp/7", "K6BP.7"]
        for i, call in enumerate(bad):
            cert, _ = self.ca.issue(f"bad{i}", callsign=call)
            self.cache_cert(cert)
        good, _ = self.ca.issue("good", callsign="W1AW")
        self.cache_cert(good)
        self.server()
        self.assertEqual(len(self.keys("w1aw")), 1)
        for account in ("k6bp", "k6bp_7", "ve3_k6bp"):
            self.assertEqual(self.keys(account), [])
        self.assertEqual(sorted(p.name for p in self.homes.iterdir()), sorted(["k6bp", "w1aw", "n0abc", "k6bp_7", "ve3_k6bp", "ve3_k6bp_p"]))

    def test_p384_key_is_converted_too(self):
        cert, _ = self.ca.issue("w1aw", callsign="W1AW", key_type="secp384r1")
        self.cache_cert(cert)
        self.server()
        (line,) = self.keys("w1aw")
        self.assertEqual(line.split()[1:3], blob_of(cert))
        self.assertEqual(line.split()[1], "ecdsa-sha2-nistp384")

    def test_refused_certificates_get_no_line(self):
        now = NOW
        refused = {
            "swl": self.ca.issue("swl", callsign="K6BP", policy=throwaway_ca.POLICY_SWL)[0],
            "nocall": self.ca.issue("nocall", callsign=None)[0],
            "expired": self.ca.issue("expired", callsign="K6BP", start=now - 5 * DAY, end=now - DAY)[0],
            "future": self.ca.issue("future", callsign="K6BP", start=now + DAY, end=now + 5 * DAY)[0],
            "servercert": self.ca.issue("servercert", callsign="K6BP", eku="serverAuth")[0],
            "ed": self.ca.issue("badkey", callsign="K6BP", key_type="secp521r1")[0],
        }
        other = throwaway_ca.ThrowawayCA(self.root / "other")
        refused["foreign"] = other.issue("foreign", callsign="K6BP")[0]
        good, _ = self.ca.issue("good", callsign="W1AW")
        for cert in (*refused.values(), good):
            self.cache_cert(cert)
        result = self.server()
        self.assertEqual(self.keys("k6bp"), [], result.stderr)
        self.assertEqual(len(self.keys("w1aw")), 1)
        for name in refused:
            self.assertIn(f"refused {self.cache / (name if name != 'ed' else 'badkey')}.pem", result.stderr)

    def test_revoked_certificate_refused_even_with_a_stale_crl_and_unlisted_one_accepted(self):
        bad, _ = self.ca.issue("revoked", callsign="K6BP")
        fine, _ = self.ca.issue("fine", callsign="W1AW")
        self.ca.revoke(bad)
        stale = self.ca.crl("stale.pem", next_update_in=-2 * DAY)
        self.cache_cert(bad)
        self.cache_cert(fine)
        self.server(crl=stale)
        self.assertEqual(self.keys("k6bp"), [])
        self.assertEqual(len(self.keys("w1aw")), 1)

    def test_no_crl_held_for_the_issuer_is_not_revoked_but_a_listed_serial_still_is(self):
        """HAM-0007 rule 15 (Bruce 2026-12-09): a certificate whose issuer has no CRL in the file passes; a held CRL that lists it still refuses it."""
        other = throwaway_ca.ThrowawayCA(self.root / "other", name="Other")
        anchors = self.root / "both-anchors.pem"
        anchors.write_text(self.ca.anchors.read_text() + other.anchors.read_text())
        inter = self.root / "both-inter.pem"
        inter.write_text(self.ca.intermediates.read_text() + other.intermediates.read_text())
        nocrl, _ = other.issue("nocrl", callsign="W1AW")
        listed, _ = self.ca.issue("listed", callsign="K6BP")
        self.ca.revoke(listed)
        for cert in (nocrl, listed):
            self.cache_cert(cert)
        args = ["sh", str(SCRIPT), "-a", str(anchors), "-i", str(inter), "-r", str(self.ca.crl("only-first.pem")), "-c", str(self.cache), "-p", str(self.passwd), "server"]
        result = subprocess.run(args, capture_output=True, text=True)
        self.assertEqual(len(self.keys("w1aw")), 1, result.stderr)
        self.assertEqual(self.keys("k6bp"), [], result.stderr)

    def test_next_run_removes_what_no_longer_passes(self):
        cert, _ = self.ca.issue("k6bp", callsign="K6BP")
        self.cache_cert(cert)
        self.server()
        self.assertEqual(len(self.keys("k6bp")), 1)
        self.ca.revoke(cert)
        self.server(crl=self.ca.crl("later.pem"))
        self.assertEqual(self.keys("k6bp"), [])

    def test_removed_certificate_loses_its_line_while_another_remains(self):
        gone, _ = self.ca.issue("k6bp", callsign="K6BP")
        kept, _ = self.ca.issue("w1aw", callsign="W1AW")
        self.cache_cert(gone)
        self.cache_cert(kept)
        self.server()
        (self.cache / gone.name).unlink()
        self.server()
        self.assertEqual(self.keys("k6bp"), [])
        self.assertEqual(len(self.keys("w1aw")), 1)

    def test_empty_or_unparsable_cache_keeps_the_last_good_files(self):
        cert, _ = self.ca.issue("k6bp", callsign="K6BP")
        self.cache_cert(cert)
        self.server()
        self.client()
        keys_before, known_before = self.keys("k6bp"), self.known()
        (self.cache / cert.name).unlink()
        for label in ("empty", "garbage"):
            if label == "garbage":
                (self.cache / "bad.pem").write_text("not a certificate\n")
            for result in (self.server(), self.client()):
                self.assertIn("keeping", result.stderr, label)
            self.assertEqual(self.keys("k6bp"), keys_before, label)
            self.assertEqual(self.known(), known_before, label)

    def test_missing_crl_leaves_the_files_alone(self):
        cert, _ = self.ca.issue("k6bp", callsign="K6BP")
        self.cache_cert(cert)
        self.server()
        before = self.keys("k6bp")
        result = self.server(crl=self.root / "nope.pem")
        self.assertEqual(result.returncode, 1)
        self.assertEqual(self.keys("k6bp"), before)

    def test_empty_or_partial_crl_or_anchors_leave_the_files_alone(self):
        cert, _ = self.ca.issue("k6bp", callsign="K6BP")
        self.cache_cert(cert)
        self.server()
        before = self.keys("k6bp")
        self.assertEqual(len(before), 1)
        bad = self.root / "bad.pem"
        for text in ("", "-----BEGIN X509 CRL-----\nMIIB\n"):
            bad.write_text(text)
            for kw in ({"crl": bad}, {"anchors": bad}):
                args = ["sh", str(SCRIPT), "-a", str(kw.get("anchors", self.ca.anchors)), "-i", str(self.ca.intermediates), "-r", str(kw.get("crl", self.crl)),
                        "-c", str(self.cache), "-p", str(self.passwd), "server"]
                result = subprocess.run(args, capture_output=True, text=True)
                self.assertEqual(result.returncode, 1, (text, kw, result.stderr))
                self.assertEqual(self.keys("k6bp"), before, (text, kw))

    def test_a_hand_written_authorized_keys_without_the_marker_survives_a_refresh(self):
        cert, _ = self.ca.issue("w1aw", callsign="W1AW")
        self.cache_cert(cert)
        mine = self.homes / "n0abc" / ".ssh"
        mine.mkdir()
        (mine / "authorized_keys").write_text("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIhandwritten admin@laptop\n")
        self.server()
        self.assertEqual((mine / "authorized_keys").read_text(), "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIhandwritten admin@laptop\n")
        self.assertEqual(len(self.keys("w1aw")), 1)

    def test_a_failed_write_keeps_the_old_authorized_keys(self):
        first, _ = self.ca.issue("k6bp", callsign="K6BP")
        second, _ = self.ca.issue("k6bp2", callsign="K6BP")
        self.cache_cert(first)
        self.server()
        old = (self.homes / "k6bp" / ".ssh" / "authorized_keys").read_text()
        self.cache_cert(second)
        self.server()
        full = (self.homes / "k6bp" / ".ssh" / "authorized_keys").read_text()
        self.assertGreater(len(full), len(old))
        (self.homes / "k6bp" / ".ssh" / "authorized_keys").write_text(old)

        def limit():  # the file system "fills up": writes past the size fail with EFBIG instead of killing the process
            signal.signal(signal.SIGXFSZ, signal.SIG_IGN)
            resource.setrlimit(resource.RLIMIT_FSIZE, (len(full) - 10, len(full) - 10))

        args = ["sh", str(SCRIPT), "-a", str(self.ca.anchors), "-i", str(self.ca.intermediates), "-r", str(self.crl), "-c", str(self.cache), "-p", str(self.passwd), "server"]
        subprocess.run(args, capture_output=True, text=True, preexec_fn=limit)
        self.assertEqual((self.homes / "k6bp" / ".ssh" / "authorized_keys").read_text(), old)
        self.assertEqual(sorted(p.name for p in (self.homes / "k6bp" / ".ssh").iterdir()), ["authorized_keys"])

    def test_paths_with_spaces_in_the_anchors_and_intermediates_arguments(self):
        spaced = self.root / "a dir with spaces"
        spaced.mkdir()
        anchors, inter = spaced / "anchors.pem", spaced / "inter mediates.pem"
        anchors.write_bytes(self.ca.anchors.read_bytes())
        inter.write_bytes(self.ca.intermediates.read_bytes())
        cert, _ = self.ca.issue("k6bp", callsign="K6BP")
        self.cache_cert(cert)
        args = ["sh", str(SCRIPT), "-a", str(anchors), "-i", str(inter), "-r", str(self.crl), "-c", str(self.cache), "-p", str(self.passwd), "server"]
        result = subprocess.run(args, capture_output=True, text=True)
        self.assertEqual(len(self.keys("k6bp")), 1, result.stderr)

    def test_client_side_known_hosts_from_node_certificates(self):
        node, _ = self.ca.issue("node", callsign="K6BP", eku="serverAuth", san="DNS:node.k6bp.ham,IP:10.1.2.3")
        swl, _ = self.ca.issue("swlnode", callsign="K6BP", eku="serverAuth", policy=throwaway_ca.POLICY_SWL, san="DNS:swl.ham")
        nocall, _ = self.ca.issue("nocallnode", callsign=None, eku="serverAuth", san="DNS:nocall.ham")
        member, _ = self.ca.issue("member", callsign="K6BP", san="DNS:member.ham")
        for cert in (node, swl, nocall, member):
            self.cache_cert(cert)
        self.client()
        names = sorted(line.split()[0] for line in self.known())
        self.assertEqual(names, ["10.1.2.3", "node.k6bp.ham"])
        self.assertEqual(self.known()[0].split()[1:3], blob_of(node))


if __name__ == "__main__":
    unittest.main()
