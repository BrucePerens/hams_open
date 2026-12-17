# SPDX-License-Identifier: GPL-2.0-or-later
"""hams-ssh-certs peer: whether a certificate PRESENTED in the connection is accepted. Nothing is cached or published beforehand: every certificate here is
new to the checker. Throwaway CA, openssl command line only."""

import base64
import datetime
import pathlib
import subprocess
import sys
import tempfile
import time
import unittest

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import test_throwaway_ca as throwaway_ca  # noqa: E402

SCRIPT = HERE.parent / "hams-ssh-certs"
NOW = datetime.datetime.now(datetime.timezone.utc)
DAY = datetime.timedelta(days=1)


def key_hex(cert):
    """The SSH wire form of the certificate's key in hex, from ssh-keygen (an independent conversion)."""
    pub = subprocess.run(["openssl", "x509", "-in", str(cert), "-noout", "-pubkey"], check=True, capture_output=True, text=True).stdout
    path = pathlib.Path(str(cert) + ".pub.pem")
    path.write_text(pub)
    line = subprocess.run(["ssh-keygen", "-i", "-m", "PKCS8", "-f", str(path)], check=True, capture_output=True, text=True).stdout.split()
    return line[0], base64.b64decode(line[1]).hex()


class PeerCheck(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = pathlib.Path(self.tmp.name)
        self.ca = throwaway_ca.ThrowawayCA(self.root / "ca")
        self.crl = self.ca.crl()
        self.passwd = self.root / "passwd"
        self.passwd.write_text("k6bp:x:1000:1000::/users/k6bp:/bin/sh\n")
        self.made = self.root / "made"
        self.adduser = self.root / "adduser"
        self.adduser.write_text(f'#!/bin/sh\necho "$1" >> {self.made}\n')
        self.adduser.chmod(0o755)

    def peer(self, presented, mode, name, offered=None, crl=None, inter=True, anchors=None):
        """Run the checker on the presented PEM text; `offered` is a certificate whose key the peer offers in the handshake (default: the first presented one)."""
        args = ["sh", str(SCRIPT), "-a", str(anchors or self.ca.anchors), "-r", str(crl or self.crl), "-p", str(self.passwd), "-u", str(self.adduser)]
        if inter:
            args += ["-i", str(self.ca.intermediates)]
        args += ["peer", mode, name]
        if offered is not None:
            args += list(key_hex(offered))
        return subprocess.run(args, input=presented, capture_output=True, text=True)

    def login(self, cert, user="k6bp", offered=True, **kw):
        return self.peer(cert.read_text(), "server", user, cert if offered is True else offered, **kw)

    def test_a_never_before_seen_valid_certificate_is_accepted(self):
        cert, _ = self.ca.issue("never-seen", callsign="K6BP")
        result = self.login(cert)
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_the_first_login_of_a_callsign_with_no_account_makes_the_account(self):
        cert, _ = self.ca.issue("new", callsign="W1AW")
        self.assertEqual(self.peer(cert.read_text(), "server", "w1aw").returncode, 0)
        self.assertEqual(self.made.read_text().split(), ["w1aw"])
        # a callsign that has one is not made again, and a certificate that fails makes nothing
        self.made.unlink()
        self.assertEqual(self.peer(self.ca.issue("known", callsign="K6BP")[0].read_text(), "server", "k6bp").returncode, 0)
        bad, _ = self.ca.issue("bad", callsign="N0ABC", policy=throwaway_ca.POLICY_SWL)
        self.assertNotEqual(self.peer(bad.read_text(), "server", "n0abc").returncode, 0)
        self.assertFalse(self.made.exists())

    def test_slash_callsigns_log_in_as_the_account_with_underscores(self):
        for call, account in (("K6BP/7", "k6bp_7"), ("VE3/K6BP", "ve3_k6bp"), ("VE3/K6BP/P", "ve3_k6bp_p")):
            cert, _ = self.ca.issue(account, callsign=call)
            self.assertEqual(self.login(cert, user=account).returncode, 0, call)
        cert, _ = self.ca.issue("slash", callsign="K6BP/7")
        self.assertNotEqual(self.login(cert, user="k6bp").returncode, 0, "the certificate of K6BP/7 is not the login k6bp")

    def test_the_login_must_be_the_callsign_of_the_certificate(self):
        cert, _ = self.ca.issue("k6bp", callsign="K6BP")
        self.assertNotEqual(self.login(cert, user="w1aw").returncode, 0)

    def test_the_offered_key_must_be_the_certificates_key(self):
        cert, _ = self.ca.issue("mine", callsign="K6BP")
        other, _ = self.ca.issue("theirs", callsign="K6BP")
        self.assertNotEqual(self.login(cert, offered=other).returncode, 0)

    def test_callsigns_outside_the_profile_are_refused(self):
        bad = ["K6BP/", "/K6BP", "K6BP//7", "A1/B2/C3/D4", "K6BP/ABCDEFGHI", "K6BP/../x", "../K6BP", "K6BP 7", "K6BP`id`", "K6BP|7", "K6BP&7", "-K6BP", "K6BP*", "K6BP\\7", "k6bp/7", "K6BP.7"]
        for i, call in enumerate(bad):
            cert, _ = self.ca.issue(f"bad{i}", callsign=call)
            self.assertNotEqual(self.login(cert).returncode, 0, call)
        self.assertFalse(self.made.exists())

    def test_p384_key_is_accepted(self):
        cert, _ = self.ca.issue("w1aw", callsign="K6BP", key_type="secp384r1")
        self.assertEqual(self.login(cert).returncode, 0)
        self.assertEqual(key_hex(cert)[0], "ecdsa-sha2-nistp384")

    def test_refused_certificates(self):
        refused = {
            "swl": self.ca.issue("swl", callsign="K6BP", policy=throwaway_ca.POLICY_SWL)[0],
            "nocall": self.ca.issue("nocall", callsign=None)[0],
            "expired": self.ca.issue("expired", callsign="K6BP", start=NOW - 5 * DAY, end=NOW - DAY)[0],
            "future": self.ca.issue("future", callsign="K6BP", start=NOW + DAY, end=NOW + 5 * DAY)[0],
            "servercert": self.ca.issue("servercert", callsign="K6BP", eku="serverAuth")[0],
            "badkey": self.ca.issue("badkey", callsign="K6BP", key_type="secp521r1")[0],
            "foreign": throwaway_ca.ThrowawayCA(self.root / "other").issue("foreign", callsign="K6BP")[0],
        }
        good, _ = self.ca.issue("good", callsign="K6BP")
        self.assertEqual(self.login(good).returncode, 0, "the control chain is accepted")
        for name, cert in refused.items():
            result = self.login(cert)
            self.assertNotEqual(result.returncode, 0, name)
            self.assertIn("refused", result.stderr, name)

    def test_an_unknown_issuer_is_refused_even_when_it_presents_its_own_chain(self):
        other = throwaway_ca.ThrowawayCA(self.root / "other")
        cert, _ = other.issue("foreign", callsign="K6BP")
        presented = cert.read_text() + other.intermediates.read_text() + other.anchors.read_text()
        result = self.peer(presented, "server", "k6bp", cert)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("chain", result.stderr)

    def test_a_presented_intermediate_is_enough_when_the_checker_holds_none(self):
        cert, _ = self.ca.issue("member", callsign="K6BP")
        presented = cert.read_text() + self.ca.intermediates.read_text()
        self.assertEqual(self.peer(presented, "server", "k6bp", cert, inter=False).returncode, 0)
        self.assertNotEqual(self.peer(cert.read_text(), "server", "k6bp", cert, inter=False).returncode, 0, "no intermediate anywhere: no chain")

    def test_revoked_certificate_refused_even_with_a_stale_crl_and_an_unlisted_one_accepted(self):
        bad, _ = self.ca.issue("revoked", callsign="K6BP")
        fine, _ = self.ca.issue("fine", callsign="K6BP")
        self.ca.revoke(bad)
        stale = self.ca.crl("stale.pem", next_update_in=-2 * DAY)
        self.assertNotEqual(self.login(bad, crl=stale).returncode, 0)
        self.assertEqual(self.login(fine, crl=stale).returncode, 0)

    def test_nothing_presented_or_garbage_is_refused(self):
        self.assertNotEqual(self.peer("", "server", "k6bp").returncode, 0)
        self.assertNotEqual(self.peer("-----BEGIN CERTIFICATE-----\nnot base64\n-----END CERTIFICATE-----\n", "server", "k6bp").returncode, 0)
        self.assertNotEqual(self.peer("\0" * 100, "server", "k6bp").returncode, 0)

    def test_no_crl_held_for_the_issuer_is_not_revoked_but_a_listed_serial_still_is(self):
        """HAM-0007 rule 15 (Bruce 2026-12-09): a certificate whose issuer has no CRL in the file passes; a held CRL that lists it still refuses it."""
        other = throwaway_ca.ThrowawayCA(self.root / "other", name="Other")
        anchors = self.root / "both-anchors.pem"
        anchors.write_text(self.ca.anchors.read_text() + other.anchors.read_text())
        inter = self.root / "both-inter.pem"
        inter.write_text(self.ca.intermediates.read_text() + other.intermediates.read_text())
        nocrl, _ = other.issue("nocrl", callsign="K6BP")
        listed, _ = self.ca.issue("listed", callsign="K6BP")
        self.ca.revoke(listed)
        only_first = self.ca.crl("only-first.pem")
        self.assertEqual(self.peer(nocrl.read_text() + other.intermediates.read_text(), "server", "k6bp", nocrl, anchors=anchors, crl=only_first, inter=False).returncode, 0, "unknown to the held CRL: not revoked")
        args = ["sh", str(SCRIPT), "-a", str(anchors), "-i", str(inter), "-r", str(only_first), "-p", str(self.passwd), "peer", "server", "k6bp"]
        self.assertNotEqual(subprocess.run(args, input=listed.read_text(), capture_output=True, text=True).returncode, 0, "a held CRL that lists it still refuses it")

    def test_missing_or_unreadable_anchors_or_crl_refuse(self):
        cert, _ = self.ca.issue("member", callsign="K6BP")
        empty = self.root / "empty"
        empty.write_text("")
        garbled = self.root / "garbled"
        garbled.write_text("-----BEGIN X509 CRL-----\nnot base64\n-----END X509 CRL-----\n")
        self.assertNotEqual(self.login(cert, crl=garbled).returncode, 0, "a present but garbled file: last good stays, refuse")
        self.assertNotEqual(self.login(cert, anchors=empty).returncode, 0)

    def test_no_crl_file_or_an_empty_one_means_nobody_is_revoked(self):
        """Bruce 2026-12-09: a node that never held a list (crl.pem absent or empty) has nothing to revoke on; the network works with no internet."""
        cert, _ = self.ca.issue("member", callsign="K6BP")
        empty = self.root / "empty-crl"
        empty.write_text("")
        for crl in (empty, self.root / "absent"):
            self.assertEqual(self.login(cert, crl=crl).returncode, 0, str(crl))
            self.assertEqual(self.peer(cert.read_text(), "server", "k6bp", cert, crl=crl).returncode, 0, "peer mode, never-seen cert: " + str(crl))

    def test_server_side_a_node_certificate_must_name_the_host_the_user_typed(self):
        node, _ = self.ca.issue("node", callsign="W1AW", eku="serverAuth", san="IP:10.1.2.3,DNS:node.ham")
        for name in ("10.1.2.3", "node.ham"):
            self.assertEqual(self.peer(node.read_text(), "client", name, node).returncode, 0, name)
        self.assertNotEqual(self.peer(node.read_text(), "client", "10.9.9.9", node).returncode, 0)
        self.assertNotEqual(self.peer(node.read_text(), "client", "node.ham", self.ca.issue("other", callsign="W1AW", eku="serverAuth", san="DNS:node.ham")[0]).returncode, 0, "another key")

    def test_a_client_certificate_cannot_stand_in_for_a_server(self):
        member, _ = self.ca.issue("member", callsign="K6BP", san="DNS:node.ham")
        self.assertNotEqual(self.peer(member.read_text(), "client", "node.ham", member).returncode, 0)

    def test_a_listener_node_certificate_is_refused_as_a_server(self):
        node, _ = self.ca.issue("swlnode", callsign="W1AW", eku="serverAuth", san="DNS:node.ham", policy=throwaway_ca.POLICY_SWL)
        self.assertNotEqual(self.peer(node.read_text(), "client", "node.ham", node).returncode, 0)

    def test_a_chain_that_arrives_slowly_in_pieces_is_judged_whole(self):
        # Dropbear writes the chain to the checker's pipe and a read of a pipe returns what has arrived: a slow or split write is not a truncated chain
        cert, _ = self.ca.issue("slow", callsign="K6BP")
        data = (cert.read_text() + self.ca.intermediates.read_text()).encode()
        args = ["sh", str(SCRIPT), "-a", str(self.ca.anchors), "-r", str(self.crl), "-p", str(self.passwd), "-i", str(self.ca.intermediates), "peer", "server", "k6bp", *key_hex(cert)]
        proc = subprocess.Popen(args, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        try:
            for i in range(0, len(data), 200):
                proc.stdin.write(data[i : i + 200])
                proc.stdin.flush()
                time.sleep(0.05)
            proc.stdin.close()
        except BrokenPipeError:  # the checker stopped reading and decided (Dropbear ignores this too); its status below says what it decided
            data = b""
        proc.wait(timeout=60)
        self.assertEqual(proc.returncode, 0, proc.stderr.read())


if __name__ == "__main__":
    unittest.main()
