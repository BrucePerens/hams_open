# SPDX-License-Identifier: AGPL-3.0-or-later
"""ham_clear_ssh against the hams-ssh programs (the none Dropbear and its certificate check, openwrt/hams-ssh) and against itself, with a throwaway CA, in the
same private namespace as the hams-ssh end to end test (no root, nothing on the real network). Needs cargo, openssl, gcc, unshare and, once, the Dropbear tarball.
Run: python3 -m unittest daemons/ham_clear_ssh/tests/test_interop.py (CARGO_TARGET_DIR is honoured)."""

# Tests [@ANCHOR: ham_clear_ssh_trust_with_helpers]
# Tests [@ANCHOR: ham_clear_ssh_verify]
# Tests [@ANCHOR: ham_clear_ssh_trust_add_crls]
# Tests [@ANCHOR: ham_clear_ssh_trust_load]
# Tests [@ANCHOR: ham_clear_ssh_config]
# Tests [@ANCHOR: ham_clear_ssh_expected_server]
# Tests [@ANCHOR: ham_clear_ssh_connect]
# Tests [@ANCHOR: ham_clear_ssh_connect_stream]
# Tests [@ANCHOR: ham_clear_ssh_client]
# Tests [@ANCHOR: ham_clear_ssh_client_exec]
# Tests [@ANCHOR: ham_clear_ssh_client_shell]
# Tests [@ANCHOR: ham_clear_ssh_client_close]
# Tests [@ANCHOR: ham_clear_ssh_server_start]
# Tests [@ANCHOR: ham_clear_ssh_server_channel_open]
# Tests [@ANCHOR: ham_clear_ssh_session]
# Tests [@ANCHOR: ham_clear_ssh_session_exit]

import os
import pathlib
import subprocess
import sys
import time
import unittest
from typing import Any

CRATE = pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0, str(CRATE.parents[1] / "openwrt" / "hams-ssh" / "tests"))
import test_hams_ssh_e2e as e2e  # noqa: E402
import test_throwaway_ca as throwaway_ca  # noqa: E402

GREETING = "Hello K6BP, you asked for: whoami\n"


class Interop(unittest.TestCase):
    ns: e2e.Namespace
    example: str
    scenario = e2e.HamsSshEndToEnd.scenario

    @classmethod
    def setUpClass(cls):
        subprocess.run(["cargo", "build", "-j8", "--example", "clear_ssh"], cwd=CRATE, check=True)
        target = pathlib.Path(os.environ.get("CARGO_TARGET_DIR", CRATE / "target")).resolve()
        cls.example = str(target / "debug" / "examples" / "clear_ssh")
        e2e.HamsSshEndToEnd.setUpClass.__func__(cls)

    @classmethod
    def tearDownClass(cls):
        e2e.HamsSshEndToEnd.tearDownClass.__func__(cls)

    def world(self, crl=None, **kw):
        world = self.scenario(**kw)
        world.build_files(crl=crl)
        (world.root / "bundle.pem").write_text(world.ca.anchors.read_text() + world.ca.intermediates.read_text())
        return world

    def ours(self, world, side):
        """The CERT KEY CA_BUNDLE CRL arguments of the example for one side."""
        if side == "node":
            return [str(world.node_chain), str(world.node_cert.with_suffix(".key")), str(world.root / "bundle.pem"), str(world.root / "crl.pem")]
        return [str(world.client / "cert.pem"), str(world.member_key), str(world.root / "bundle.pem"), str(world.client / "crl.pem")]

    def serve_ours(self, args):
        log = (args[-1] / "ours.log").open("w")
        env = dict(os.environ, HAMS_SSH_ID_SECONDS=e2e.ID_SECONDS)
        server = self.ns.popen("timeout", "60", self.example, "serve", *args[:-1], e2e.LOOPBACK + ":" + e2e.PORT, stderr=log, env=env)
        time.sleep(1)
        return server, log

    def run_ours(self, world, port=e2e.PORT, command=e2e.COMMAND):
        env = dict(os.environ, HAMS_SSH_ID_SECONDS=e2e.ID_SECONDS)
        return self.ns.run(self.example, "run", *self.ours(world, "member"), e2e.LOOPBACK, port, command, env=env)

    def against_dropbear(self, world, **kw):
        server = world.serve()
        time.sleep(1)
        try:
            return self.run_ours(world, **kw)
        finally:
            world.stop(server)

    def tapped(self, world, *flip, command=e2e.COMMAND):
        prefix = str(world.root / "wire")
        server = world.serve()
        tap = self.ns.popen(sys.executable, str(pathlib.Path(e2e.__file__).parent / "test_tap_proxy.py"), e2e.TAP, e2e.PORT, prefix, *flip)
        time.sleep(1)
        try:
            result = self.run_ours(world, port=e2e.TAP, command=command)
        finally:
            world.stop(server)
            tap.wait(timeout=30)
        return result, pathlib.Path(prefix + ".c2s").read_bytes(), pathlib.Path(prefix + ".s2c").read_bytes()

    # our client, hams-dropbear server

    def test_our_client_logs_in_to_hams_dropbear_in_the_clear_and_both_identify(self):
        result, sent, received = self.tapped(self.world(), command="sleep 5; " + e2e.COMMAND)
        self.assertEqual(result.stdout.strip(), e2e.OUT, result.stderr)
        self.assertIn(e2e.OUT.encode(), received, "output in plain text")
        self.assertIn(b"CLEAR_", sent, "command in plain text")
        for call, wire in (("W1AW", received), ("K6BP", sent)):
            text = b"\x00\x00\x00\x07DE " + call.encode()
            self.assertGreaterEqual(wire.count(b"\x04\x01" + text), 3, call + " identifies at the start and every interval")
            self.assertEqual(wire.count(b"\x01\x00\x00\x00\x0b" + text), 1, call + " identifies in the disconnect")

    def test_a_flipped_bit_ends_the_session(self):
        result, _, _ = self.tapped(self.world(), "--flip-s2c", e2e.OUT)
        self.assertNotEqual(result.returncode, 0)
        self.assertNotIn("CLEAR_", result.stdout)

    def test_our_client_refuses_bad_servers(self):
        cases: dict[str, dict[str, Any]] = {
            "listener": {"node_kw": {"policy": throwaway_ca.POLICY_SWL}},
            "no callsign": {"node_kw": {"callsign": None}},
            "expired": {"node_kw": {"start": e2e.NOW - 5 * e2e.DAY, "end": e2e.NOW - e2e.DAY}},
            "wrong name": {"node_kw": {"san": "DNS:elsewhere.example"}},
            "client only": {"node_kw": {"eku": "clientAuth"}},
        }
        for label, kw in cases.items():
            with self.subTest(label):
                result = self.against_dropbear(self.world(**kw))
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("Refused", result.stderr)
        revoked = self.scenario()
        revoked.ca.revoke(revoked.node_cert)
        revoked.build_files(crl=revoked.ca.crl("stale.pem", next_update_in=-2 * e2e.DAY))
        (revoked.root / "bundle.pem").write_text(revoked.ca.anchors.read_text() + revoked.ca.intermediates.read_text())
        result = self.against_dropbear(revoked)
        self.assertIn("Revoked", result.stderr)

    # hams-ssh (dbclient) and our own client, our server

    def test_hams_ssh_logs_in_to_our_server(self):
        world = self.world()
        server, log = self.serve_ours(self.ours(world, "node") + [world.root])
        try:
            result = world.connect(command="whoami")
        finally:
            server.terminate()
            server.wait()
            log.close()
        self.assertEqual(result.stdout, GREETING, result.stderr + (world.root / "ours.log").read_text())

    def test_our_server_refuses_bad_clients(self):
        bad: dict[str, dict[str, Any]] = {"listener": {"member_kw": {"policy": throwaway_ca.POLICY_SWL}}, "no callsign": {"member_callsign": None}, "expired": {"member_kw": {"start": e2e.NOW - 5 * e2e.DAY, "end": e2e.NOW - e2e.DAY}}}
        for label, kw in bad.items():
            with self.subTest(label):
                world = self.world(**kw)
                server, log = self.serve_ours(self.ours(world, "node") + [world.root])
                try:
                    result = world.connect(command="whoami")
                    # The client can be gone before the server has written why: wait for that line before stopping the server.
                    deadline = time.monotonic() + 15
                    while label != "no callsign" and time.monotonic() < deadline and "refused" not in (world.root / "ours.log").read_text():
                        time.sleep(0.1)
                finally:
                    server.terminate()
                    server.wait()
                    log.close()
                self.assertNotEqual(result.returncode, 0)
                self.assertNotIn("Hello", result.stdout)
                if label != "no callsign":  # hams-ssh itself will not start without one
                    self.assertIn("refused", (world.root / "ours.log").read_text())

    def test_plain_openssh_cannot_negotiate_an_encrypting_cipher(self):
        world = self.world()
        server, log = self.serve_ours(self.ours(world, "node") + [world.root])
        try:
            result = self.ns.run("ssh", "-F", "none", "-o", "BatchMode=yes", "-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null", "-p", e2e.PORT, "k6bp@" + e2e.LOOPBACK, "whoami")
        finally:
            server.terminate()
            server.wait()
            log.close()
        self.assertNotEqual(result.returncode, 0)
        self.assertNotIn("Hello", result.stdout)

    def test_two_members_station_to_station_by_callsign(self):
        world = self.world()
        other, other_key = world.ca.issue("serving-member", callsign="N0ABC")
        chain = world.root / "serving.pem"
        chain.write_text(other.read_text() + world.ca.intermediates.read_text())
        server, log = self.serve_ours([str(chain), str(other_key), str(world.root / "bundle.pem"), str(world.root / "crl.pem"), world.root])
        try:
            call = lambda name: self.ns.run(self.example, "call", *self.ours(world, "member"), e2e.LOOPBACK, e2e.PORT, name, "whoami")
            good, wrong = call("N0ABC"), call("W1AW")
        finally:
            server.terminate()
            server.wait()
            log.close()
        self.assertEqual(good.stdout, GREETING, good.stderr + (world.root / "ours.log").read_text())
        self.assertNotEqual(wrong.returncode, 0)
        self.assertIn("expected W1AW", wrong.stderr)

    def test_identity_branch_name_constraints_are_accepted(self):
        """HAM-0008: the identity CA excludes every DNS name and IP address; a member certificate must still verify."""
        original = throwaway_ca.ThrowawayCA._sign

        def constrained(ca, csr, ext, *args, **kw):
            ext.write_text(ext.read_text() + "nameConstraints=critical,excluded;DNS:.,excluded;IP:0.0.0.0/0.0.0.0,excluded;IP:0:0:0:0:0:0:0:0/0:0:0:0:0:0:0:0\n")
            return original(ca, csr, ext, *args, **kw)

        throwaway_ca.ThrowawayCA._sign = constrained
        try:
            world = self.world()
        finally:
            throwaway_ca.ThrowawayCA._sign = original
        other, other_key = world.ca.issue("serving-member", callsign="N0ABC")
        (world.root / "serving.pem").write_text(other.read_text() + world.ca.intermediates.read_text())
        server, log = self.serve_ours([str(world.root / "serving.pem"), str(other_key), str(world.root / "bundle.pem"), str(world.root / "crl.pem"), world.root])
        try:
            result = self.ns.run(self.example, "call", *self.ours(world, "member"), e2e.LOOPBACK, e2e.PORT, "N0ABC", "whoami")
        finally:
            server.terminate()
            server.wait()
            log.close()
        self.assertEqual(result.stdout, GREETING, result.stderr + (world.root / "ours.log").read_text())


if __name__ == "__main__":
    unittest.main()
