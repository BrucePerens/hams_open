# SPDX-License-Identifier: GPL-2.0-or-later
"""End to end: the none Dropbear server and client, the certificate check and the hams-ssh wrapper, in a private user+mount+network namespace (no root, nothing
on the real network) with a throwaway CA. Each end presents its certificate in the connection; nothing is published or cached beforehand. Proves the refusals
(listener, callsign-less, revoked, unknown issuer, expired, a certificate with someone else's key), that a never-before-seen member gets in (and gets an account), that a flipped byte kills the session, and that
the shell bytes cross the wire in the clear, and that each end identifies itself (97.119): "DE CALL" at the start and every interval, the call in the disconnect."""

import datetime
import os
import pathlib
import subprocess
import sys
import tempfile
import time
import unittest

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import test_throwaway_ca as throwaway_ca  # noqa: E402

SSH = HERE.parent
LOOPBACK = "127.0.0.1"  # burn-ignore-self-hosted-server: server, tap and client all run in the same private test namespace
PORT, TAP = "2022", "2023"
OUT = "CLEAR_BYTES_42"  # the command prints this; the command text itself never contains it whole
COMMAND = "printf '%s%s\\n' CLEAR_ BYTES_42"
NOW = datetime.datetime.now(datetime.timezone.utc)
DAY = datetime.timedelta(days=1)
ID_SECONDS = "2"  # the test interval; the installed default is 540 (9 minutes)
ACCOUNTS = ("k6bp", "w1aw")
SHIM = "#include <grp.h>\n#include <sys/types.h>\nint initgroups(const char *u, gid_t g) { return 0; }\n"
SHIM += "int setgroups(size_t n, const gid_t *l) { return 0; }\n"


class Namespace:
    """A private namespace held open by a shell waiting on a fifo; commands run inside it with nsenter. /etc/passwd there is the test's own."""

    def __init__(self, base, passwd):
        self.fifo = base / "hold"
        os.mkfifo(self.fifo)
        self.ready = base / "ns-ready"
        script = 'mount --bind "$1" /etc/passwd && ip link set lo up && : > "$3" && read x < "$2"'
        self.holder = subprocess.Popen(["unshare", "-Urmn", "sh", "-c", script, "sh", str(passwd), str(self.fifo), str(self.ready)])
        for _ in range(100):
            if self.ready.exists():
                break
            time.sleep(0.1)
        else:
            raise RuntimeError("namespace did not come up")

    def argv(self, *command):
        return ["nsenter", "-t", str(self.holder.pid), "-U", "-m", "-n", "--preserve-credentials", "--", *command]

    def run(self, *command, **kw):
        return subprocess.run(self.argv(*command), capture_output=True, text=True, timeout=60, **kw)

    def popen(self, *command, **kw):
        return subprocess.Popen(self.argv(*command), **kw)

    def close(self):
        with open(self.fifo, "w") as fifo:
            fifo.write("\n")
        self.holder.wait()


class Scenario:
    """One test's stations: node (server) certificate and key, member (user) certificate and key, their roots and CRL, and the daemon's accounts."""

    def __init__(self, case, name, node_kw=None, member_kw=None, member_callsign="K6BP"):
        self.case = case
        self.root = case.base / name
        self.root.mkdir()
        self.ca = throwaway_ca.ThrowawayCA(self.root / "ca")
        self.node_cert, node_key = self.ca.issue("node", **{"callsign": "W1AW", "eku": "serverAuth", "san": "IP:" + LOOPBACK, **(node_kw or {})})
        self.member_cert, self.member_key = self.ca.issue("member", **{"callsign": member_callsign, **(member_kw or {})})
        self.host_key = self.root / "host_key"
        subprocess.run([str(case.bin / "hams-dropbearconvert"), "openssh", "dropbear", str(node_key), str(self.host_key)], check=True, capture_output=True)
        self.client = self.root / "client"
        self.client.mkdir()
        self.crl = self.ca.crl()

    def build_files(self, crl=None, member_key=None):
        """What the node and the member hold before connecting: the pinned roots and the CRL (fetched), their own certificate chain and key. No other certificate."""
        crl = crl or self.crl
        self.node_chain = self.root / "node-chain.pem"
        self.node_chain.write_text(self.node_cert.read_text() + self.ca.intermediates.read_text())
        shutil_copy(self.ca.anchors, self.client / "anchors.pem")
        shutil_copy(crl, self.client / "crl.pem")
        shutil_copy(self.ca.anchors, self.root / "anchors.pem")
        shutil_copy(crl, self.root / "crl.pem")
        (self.client / "cert.pem").write_text(self.member_cert.read_text() + self.ca.intermediates.read_text())
        subprocess.run([str(self.case.bin / "hams-dropbearconvert"), "openssh", "dropbear", str(member_key or self.member_key), str(self.client / "key")], check=True, capture_output=True)

    def serve(self, call="W1AW", cert=True):
        self.log = (self.root / "server.log").open("w")
        env = dict(os.environ, LD_PRELOAD=str(self.case.shim), HAMS_SSH_ID_SECONDS=ID_SECONDS, HAMS_SSH_CERT_CHECK=str(SSH / "hams-ssh-certs"),
                   HAMS_SSH_ANCHORS=str(self.root / "anchors.pem"), HAMS_SSH_CRL=str(self.root / "crl.pem"), HAMS_SSH_ADDUSER=str(self.case.adduser), HAMS_TEST_PASSWD=str(self.case.passwd))
        if cert:
            env["HAMS_SSH_CERT_FILE"] = str(self.node_chain)
        if call:
            env["HAMS_SSH_CALL"] = call
        return self.case.ns.popen("timeout", "40", str(self.case.bin / "hams-dropbear"), "-F", "-E", "-s", "-r", str(self.host_key), "-p", LOOPBACK + ":" + PORT,
                                  stderr=self.log, env=env)

    def connect(self, user="k6bp", port=PORT, command=COMMAND):
        env = dict(os.environ, PATH=str(self.case.bin) + ":" + os.environ["PATH"], HAMS_SSH_DIR=str(self.client), HAMS_SSH_PORT=port, HAMS_SSH_ID_SECONDS=ID_SECONDS)
        return self.case.ns.run("sh", str(SSH / "files" / "usr" / "bin" / "hams-ssh"), user + "@" + LOOPBACK, command, env=env)

    def stop(self, server):
        server.terminate()
        server.wait()
        self.log.close()

    def server_log(self):
        return (self.root / "server.log").read_text()


def shutil_copy(src, dst):
    pathlib.Path(dst).write_bytes(pathlib.Path(src).read_bytes())


class HamsSshEndToEnd(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        # Dropbear wants every directory up to an account's home owned by the user (or root) and not group/other writable, so the work dir is under $HOME, mode 700.
        cls.base = pathlib.Path(tempfile.mkdtemp(prefix="hams-ssh-e2e-", dir=pathlib.Path.home()))
        cls.base.chmod(0o700)
        cls.bin = cls.base / "bin"
        subprocess.run([str(SSH / "build_hams_dropbear.sh"), "-o", str(cls.bin)], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        # In a user namespace the daemon cannot call setgroups; a two-function preload stands in for it. Nothing else of the daemon is changed.
        (cls.base / "shim.c").write_text(SHIM)
        cls.shim = cls.base / "shim.so"
        (cls.bin / "hams-ssh-certs").symlink_to(SSH / "hams-ssh-certs")  # on the PATH like the installed package
        cls.adduser = cls.base / "adduser"  # what hams-ssh-adduser does, on the test's passwd file
        cls.adduser.write_text(f'#!/bin/sh\nmkdir -m 700 "{cls.base}/accounts/$1" && echo "$1:x:0:0::{cls.base}/accounts/$1:/bin/sh" >> "$HAMS_TEST_PASSWD"\n')
        cls.adduser.chmod(0o755)
        subprocess.run(["gcc", "-shared", "-fPIC", "-o", str(cls.shim), str(cls.base / "shim.c")], check=True)
        cls.passwd = cls.base / "passwd"
        lines = []
        for account in ACCOUNTS:
            home = cls.base / "accounts" / account
            home.mkdir(parents=True)
            home.chmod(0o700)
            lines.append(f"{account}:x:0:0::{home}:/bin/sh\n")
        cls.passwd.write_text("".join(lines))
        cls.ns = Namespace(cls.base, cls.passwd)
        cls.count = 0

    @classmethod
    def tearDownClass(cls):
        cls.ns.close()
        subprocess.run(["rm", "-rf", str(cls.base)], check=True)

    def scenario(self, **kw):
        type(self).count += 1
        return Scenario(self, f"s{self.count}", **kw)

    def attempt(self, world, **kw):
        server = world.serve()
        time.sleep(1)
        try:
            return world.connect(**kw)
        finally:
            world.stop(server)

    def assert_logged_in(self, world, result):
        self.assertEqual(result.stdout.strip(), OUT, result.stderr)
        self.assertIn("Pubkey auth succeeded for 'k6bp'", world.server_log())

    def assert_no_session(self, world, result):
        self.assertNotEqual(result.returncode, 0)
        self.assertNotIn(OUT, result.stdout)
        self.assertNotIn("auth succeeded", world.server_log(), "no authenticated session, so no channel and no shell data")

    def test_a_licensed_member_and_node_log_in(self):
        world = self.scenario()
        world.build_files()
        self.assert_logged_in(world, self.attempt(world))

    def test_refuse_swl_certificate(self):
        # as the client: the listener certificate gets no authorized_keys line, the server refuses the key; as the server: the client has no known_hosts line, refuses the host key
        member = self.scenario(member_kw={"policy": throwaway_ca.POLICY_SWL})
        member.build_files()
        self.assert_no_session(member, self.attempt(member))
        node = self.scenario(node_kw={"policy": throwaway_ca.POLICY_SWL})
        node.build_files()
        result = self.attempt(node)
        self.assert_no_session(node, result)
        self.assertIn("validate host key", result.stderr)
        # the same chain with a licensed certificate is accepted, so the refusals above are the rule and not the setup
        good = self.scenario()
        good.build_files()
        self.assert_logged_in(good, self.attempt(good))

    def test_refuse_callsignless_certificate(self):
        member = self.scenario(member_callsign=None)
        member.build_files()
        self.assert_no_session(member, self.attempt(member))
        node = self.scenario(node_kw={"callsign": None})
        node.build_files()
        result = self.attempt(node)
        self.assert_no_session(node, result)
        self.assertIn("validate host key", result.stderr)
        good = self.scenario()
        good.build_files()
        self.assert_logged_in(good, self.attempt(good))

    def test_refuse_revoked_certificate(self):
        stale = -2 * DAY  # a CRL past its nextUpdate still revokes, and never locks anybody else out
        member = self.scenario()
        member.ca.revoke(member.member_cert)
        member.build_files(crl=member.ca.crl("stale.pem", next_update_in=stale))
        self.assert_no_session(member, self.attempt(member))
        node = self.scenario()
        node.ca.revoke(node.node_cert)
        node.build_files(crl=node.ca.crl("stale.pem", next_update_in=stale))
        result = self.attempt(node)
        self.assert_no_session(node, result)
        self.assertIn("validate host key", result.stderr)
        unlisted = self.scenario()
        other, _ = unlisted.ca.issue("other", callsign="N0ABC")
        unlisted.ca.revoke(other)
        unlisted.build_files(crl=unlisted.ca.crl("stale.pem", next_update_in=stale))
        self.assert_logged_in(unlisted, self.attempt(unlisted))

    def test_refuse_expired_foreign_and_stolen_certificates(self):
        expired = self.scenario(member_kw={"start": NOW - 5 * DAY, "end": NOW - DAY})
        expired.build_files()
        self.assert_no_session(expired, self.attempt(expired))
        # an unknown issuer: the member's certificate chains to a CA this node does not trust, though it presents the whole chain
        foreign = self.scenario()
        other = throwaway_ca.ThrowawayCA(foreign.root / "other")
        foreign.member_cert, foreign.member_key = other.issue("member", callsign="K6BP")
        foreign.ca_member = other
        foreign.build_files()
        (foreign.client / "cert.pem").write_text(foreign.member_cert.read_text() + other.intermediates.read_text() + other.anchors.read_text())
        self.assert_no_session(foreign, self.attempt(foreign))
        # a node certificate of an unknown issuer: the client refuses the host
        rogue = self.scenario()
        rogue.node_cert, _ = throwaway_ca.ThrowawayCA(rogue.root / "rogue").issue("node", callsign="W1AW", eku="serverAuth", san="IP:" + LOOPBACK)
        rogue.build_files()
        result = self.attempt(rogue)
        self.assert_no_session(rogue, result)
        self.assertIn("validate host key", result.stderr)
        # someone else's certificate without its key: the signature does not match the certificate's key
        stolen = self.scenario()
        _, other_key = stolen.ca.issue("thief", callsign="K6BP")
        stolen.build_files(member_key=other_key)
        self.assert_no_session(stolen, self.attempt(stolen))

    def test_a_node_that_presents_no_certificate_is_refused(self):
        world = self.scenario()
        world.build_files()
        server = world.serve(cert=False)
        time.sleep(1)
        try:
            result = world.connect()
        finally:
            world.stop(server)
        self.assert_no_session(world, result)
        self.assertIn("validate host key", result.stderr)

    def test_a_never_before_seen_member_gets_in_and_an_account_is_made(self):
        world = self.scenario(member_callsign="N0NEW")
        world.build_files()
        result = self.attempt(world, user="n0new")
        self.assertEqual(result.stdout.strip(), OUT, result.stderr)
        self.assertIn("Pubkey auth succeeded for 'n0new'", world.server_log())
        self.assertIn("n0new:", self.passwd.read_text())

    def test_shell_bytes_travel_in_the_clear(self):
        world = self.scenario()
        world.build_files()
        prefix = str(world.root / "wire")
        server, tap = world.serve(), self.ns.popen(sys.executable, str(HERE / "test_tap_proxy.py"), TAP, PORT, prefix)
        time.sleep(1)
        try:
            result = world.connect(port=TAP)
        finally:
            world.stop(server)
            tap.wait(timeout=30)
        self.assertEqual(result.stdout.strip(), OUT, result.stderr)
        sent, received = pathlib.Path(prefix + ".c2s").read_bytes(), pathlib.Path(prefix + ".s2c").read_bytes()
        self.assertIn(OUT.encode(), received, "the command's output crosses the wire as plain text")
        self.assertIn(b"CLEAR_", sent)
        self.assertIn(b"k6bp", sent, "the user name is plain text")
        self.assertIn(b"ecdsa-sha2-nistp256", sent + received)
        self.assertIn(b"none", sent + received, "the key exchange offers only the none cipher, in the clear")

    def test_mac_tamper_kills_session(self):
        world = self.scenario()
        world.build_files()
        prefix = str(world.root / "wire")
        server, tap = world.serve(), self.ns.popen(sys.executable, str(HERE / "test_tap_proxy.py"), TAP, PORT, prefix, "--flip-s2c", OUT)
        time.sleep(1)
        try:
            result = world.connect(port=TAP)
        finally:
            world.stop(server)
            tap.wait(timeout=30)
        self.assertNotEqual(result.returncode, 0)
        self.assertNotIn("CLEAR_", result.stdout, "the altered packet is never delivered")
        self.assertIn("Integrity error", result.stderr)

    def test_both_stations_identify_at_the_start_every_interval_and_in_the_disconnect(self):
        world = self.scenario()
        world.build_files()
        prefix = str(world.root / "wire")
        server, tap = world.serve(), self.ns.popen(sys.executable, str(HERE / "test_tap_proxy.py"), TAP, PORT, prefix)
        time.sleep(1)
        try:
            result = world.connect(port=TAP, command="sleep 5; " + COMMAND)  # idle for 2.5 intervals
        finally:
            world.stop(server)
            tap.wait(timeout=30)
        self.assertEqual(result.stdout.strip(), OUT, result.stderr)
        for call, wire in (("W1AW", prefix + ".s2c"), ("K6BP", prefix + ".c2s")):
            data = pathlib.Path(wire).read_bytes()
            text = b"\x00\x00\x00\x07DE " + call.encode()
            self.assertGreaterEqual(data.count(b"\x04\x01" + text + b"\x00\x00\x00\x00"), 3, f"{call}: DEBUG at the start, then every interval, while the session is idle")
            self.assertEqual(data.count(b"\x01\x00\x00\x00\x0b" + text + b"\x00\x00\x00\x00"), 1, f"{call}: the disconnect carries the call")

    def test_a_station_with_no_call_sign_does_not_start(self):
        world = self.scenario()
        world.build_files()
        server = world.serve(call=None)
        time.sleep(1)
        try:
            result = world.connect()
        finally:
            world.stop(server)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("HAMS_SSH_CALL", world.server_log())
        self.assertNotIn(OUT, result.stdout)


if __name__ == "__main__":
    unittest.main()
