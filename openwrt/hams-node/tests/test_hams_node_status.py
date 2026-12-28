# SPDX-License-Identifier: GPL-2.0-or-later
"""Tests for hams-node-status with stand-ins for uclient-fetch (canned replies in order, requests logged), usign (a real Ed25519 check in
usign's file layout), wg, ip, ifdown/ifup, the init scripts and the report/traffic daemons (every call logged)."""

import base64
import hashlib
import concurrent.futures
import json
import os
import pathlib
import subprocess
import tempfile
import unittest

from cryptography.hazmat.primitives import serialization
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

HERE = pathlib.Path(__file__).resolve().parent
SCRIPT = HERE.parent / "files" / "usr" / "sbin" / "hams-node-status"
FETCH = """#!/usr/bin/env python3
import os, sys
args = sys.argv[1:]
post = [a for a in args if a.startswith("--post-data=")][0]
open(os.environ["FAKE"] + "/calls", "a").write(args[-1] + " " + post + "\\n")
queue = os.environ["FAKE"] + "/replies"
if not os.path.exists(queue):
    sys.exit(1)
lines = open(queue).read().splitlines()
if not lines:
    sys.exit(1)
open(queue, "w").write("\\n".join(lines[1:]) + ("\\n" if lines[1:] else ""))
if lines[0] == "FAIL":
    sys.exit(1)
reply = lines[0]
if reply.startswith("SIGN "):
    # a status the portal would sign for THIS request: its nonce is echoed from the request unless the test names another one
    import base64, hashlib, json
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
    spec = json.loads(reply[5:])
    body = spec["body"]
    if body.get("nonce") == "@request":
        body["nonce"] = json.loads(post.split("=", 1)[1])["params"]["nonce"]
    key = Ed25519PrivateKey.from_private_bytes(bytes.fromhex(open(os.environ["FAKE"] + "/seed").read()))
    raw = key.public_key().public_bytes_raw()
    payload = json.dumps(body, separators=(",", ":"), sort_keys=True).encode()
    sig = base64.b64encode(b"Ed" + hashlib.sha256(raw).digest()[:8] + key.sign(payload)).decode()
    if spec.get("tamper"):
        payload = payload.replace(*[x.encode() for x in spec["tamper"]])
    reply = json.dumps({"jsonrpc": "2.0", "id": None, "result": {"status": "success", "payload": base64.b64encode(payload).decode(), "signature": sig}})
open(args[args.index("-O") + 1], "w").write(reply)
"""
# usign -V -m MESSAGE -p PUBFILE -x SIGFILE with usign's layout: line 2 of each file is base64("Ed" + keynum + key or signature)
USIGN = """#!/usr/bin/env python3
import base64, sys
from cryptography.exceptions import InvalidSignature
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PublicKey
a = sys.argv[1:]
msg = open(a[a.index("-m") + 1], "rb").read()
pub = base64.b64decode(open(a[a.index("-p") + 1]).read().splitlines()[1])
sig = base64.b64decode(open(a[a.index("-x") + 1]).read().splitlines()[1])
try:
    assert pub[:10] == sig[:10]
    Ed25519PublicKey.from_public_bytes(pub[10:]).verify(sig[10:], msg)
except (InvalidSignature, AssertionError):
    sys.exit(1)
"""
LOGGER = """#!/bin/sh
echo "$(basename "$0") $*" >> "$FAKE/actions"
"""
# socat stand-in: "socat -T5 -b 65536 - UDP6:[ADDRESS]:PORT" talks to the neighbour whose state directory is in $NEIGHBOUR (its hams-node-status serve), the address is logged
NC = """#!/bin/sh
echo "socat $*" >> "$FAKE/actions"
[ -n "${NEIGHBOUR:-}" ] || exit 1
SOCAT_PEERADDR=2001:db8::7 exec sh "$SCRIPT" -s "$NEIGHBOUR" serve
"""
TIMEOUT = """#!/bin/sh
shift
exec "$@"
"""
ENTRY_A = {"id": 3, "key": "KEYAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=", "prefixes": ["2001:db8:ab00:30::/60"], "reason": "emergency"}
ENTRY_B = {"id": 4, "key": "KEYBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB=", "prefixes": ["2001:db8:ab00:40::/60", "2001:db8:ab01::/48"], "reason": "abuse"}


class Signer:
    def __init__(self):
        self.key = Ed25519PrivateKey.generate()
        self.seed = self.key.private_bytes(serialization.Encoding.Raw, serialization.PrivateFormat.Raw, serialization.NoEncryption()).hex()
        self.raw = self.key.public_key().public_bytes(serialization.Encoding.Raw, serialization.PublicFormat.Raw)
        self.keynum = hashlib.sha256(self.raw).digest()[:8]
        self.public_line = base64.b64encode(b"Ed" + self.keynum + self.raw).decode()

    def reply(self, body):
        payload = json.dumps(body, separators=(",", ":"), sort_keys=True).encode()
        sig = base64.b64encode(b"Ed" + self.keynum + self.key.sign(payload)).decode()
        return json.dumps({"jsonrpc": "2.0", "id": None, "result": {"status": "success", "payload": base64.b64encode(payload).decode(), "signature": sig}})


class StatusTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = pathlib.Path(tmp.name)
        self.fake = self.root / "fake"
        self.fake.mkdir()
        self.state = self.root / "state"
        self.state.mkdir()
        self.signer = Signer()
        (self.fake / "seed").write_text(self.signer.seed)
        (self.state / "device_token").write_text("tok_en-1\n")
        (self.state / "wg.key").write_text("private\n")
        (self.state / "deprecation.pub").write_text(self.signer.public_line + "\n")
        self.cron = self.root / "crontab"
        bindir, initdir = self.root / "bin", self.root / "init.d"
        bindir.mkdir()
        initdir.mkdir()
        for name, text in (("uclient-fetch", FETCH), ("usign", USIGN), ("wg", LOGGER), ("ip", LOGGER), ("ifdown", LOGGER), ("ifup", LOGGER),
                           ("socat", NC), ("timeout", TIMEOUT), ("hams-node-report", LOGGER), ("hams-node-traffic", LOGGER), ("hams-node-mtls", LOGGER), ("hams-node-ssh", LOGGER)):
            (bindir / name).write_text(text)
            (bindir / name).chmod(0o755)
        for name in ("hams-node-bird", "hams-node-ondemand"):
            (initdir / name).write_text(LOGGER.replace("basename \"$0\"", "echo init.d/%s" % name).replace('$(echo init.d/%s)' % name, "init.d/%s" % name))
            (initdir / name).chmod(0o755)
        self.initdir = initdir
        self.env = dict(os.environ, FAKE=str(self.fake), PATH="%s:%s:%s" % (bindir, HERE, os.environ["PATH"]), SCRIPT=str(SCRIPT))

    def queue(self, *replies):
        (self.fake / "replies").write_text("\n".join(replies) + "\n")

    def status(self, state="ok", list_seq=1, reason="", signer=None, nonce="@request", tamper=None):
        """A signed status the portal would send; `nonce` "@request" echoes the one in the request (what a live portal does)."""
        body = {"kind": "status", "state": state, "reason": reason, "list_seq": list_seq, "list_updated": "2026-11-23T00:00:00Z"}
        if nonce is not None:
            body["nonce"] = nonce
        if signer is not None:
            return signer.reply(body)
        return "SIGN " + json.dumps({"body": body, "tamper": tamper})

    def run_script(self, command="run"):
        return subprocess.run(["sh", str(SCRIPT), "-u", "https://portal.example", "-s", str(self.state), "-c", str(self.cron), "-i", "wgtest", "-d", str(self.initdir), command],
                              env=self.env, capture_output=True, text=True, timeout=60)

    def actions(self):
        path = self.fake / "actions"
        return path.read_text().splitlines() if path.exists() else []

    def calls(self):
        path = self.fake / "calls"
        return [(line.split(" ", 1)[0], json.loads(line.split(" --post-data=", 1)[1])["params"]) for line in path.read_text().splitlines()] if path.exists() else []

    def test_a_signed_disabled_turns_the_node_off_and_keeps_the_configuration(self):
        self.queue(self.status("disabled", reason="botnet traffic"))
        result = self.run_script()
        self.assertEqual(result.returncode, 0, result.stderr)
        actions = self.actions()
        for expected in ("ifdown wgtest", "ip -6 route flush dev wgtest", "init.d/hams-node-bird stop", "init.d/hams-node-ondemand stop", "hams-node-report stop", "hams-node-traffic stop"):
            self.assertIn(expected, actions)
        self.assertEqual((self.state / "disabled").read_text().strip(), "botnet traffic", "the reason is kept for LuCI")
        self.assertTrue((self.state / "device_token").exists(), "configuration kept")
        self.assertTrue((self.state / "wg.key").exists(), "configuration kept")
        self.assertEqual(self.calls()[0][0], "https://portal.example/api/ipv6/status")
        self.assertEqual(self.calls()[0][1]["token"], "tok_en-1")
        self.queue(self.status("disabled", reason="botnet traffic"))
        before = len(self.actions())
        self.assertEqual(self.run_script().returncode, 0)
        self.assertEqual(len(self.actions()), before, "already off: nothing is repeated")

    def test_no_information_never_disables_a_router_fail_open(self):
        for replies in (["FAIL"], [], ["not json"], ['{"result":{"status":"error","message":"refused"}}'],
                        [Signer().reply({"kind": "status", "state": "disabled", "reason": "x", "list_seq": 1})]):
            if replies:
                self.queue(*replies)
            else:
                (self.fake / "replies").unlink(missing_ok=True)
            result = self.run_script()
            self.assertEqual(result.returncode, 4, (replies, result.stderr))
            self.assertEqual(self.actions(), [], "unreachable, unsigned, refused or wrongly signed: the router stays as it is")
            self.assertFalse((self.state / "disabled").exists())
        self.queue(self.status("disabled", reason="x", tamper=["disabled", "disablex"]))
        self.assertEqual(self.run_script().returncode, 4, "a tampered payload")
        self.assertEqual(self.actions(), [])
        (self.state / "deprecation.pub").unlink()
        self.queue(self.status("disabled", reason="x"))
        self.assertEqual(self.run_script().returncode, 4, "no key to verify with: no information")
        self.assertEqual(self.actions(), [])

    def test_an_unreachable_server_keeps_a_disabled_router_disabled(self):
        self.queue(self.status("disabled", reason="r"))
        self.run_script()
        self.queue("FAIL")
        self.assertEqual(self.run_script().returncode, 4)
        self.assertTrue((self.state / "disabled").exists(), "the last known state is kept")
        self.assertNotIn("ifup wgtest", self.actions())

    def test_a_signed_ok_turns_it_back_on_and_an_older_status_is_a_replay(self):
        self.queue(self.status("disabled", reason="r", list_seq=5))
        self.run_script()
        self.queue(self.status("ok", list_seq=4))
        self.assertEqual(self.run_script().returncode, 4, "older than the last accepted status: replay, ignored")
        self.assertTrue((self.state / "disabled").exists())
        self.queue(self.status("ok", list_seq=5), self.signer.reply({"kind": "full", "seq": 5, "entries": []}))
        self.assertEqual(self.run_script().returncode, 0)
        self.assertFalse((self.state / "disabled").exists())
        for expected in ("ifup wgtest", "init.d/hams-node-bird start", "init.d/hams-node-ondemand start", "hams-node-report start", "hams-node-traffic start"):
            self.assertIn(expected, self.actions())

    def full(self, seq, *entries):
        return self.signer.reply({"kind": "full", "seq": seq, "issued": "1999-01-01T00:00:00Z", "entries": list(entries)})

    def delta(self, old, seq, add=(), remove=()):
        return self.signer.reply({"kind": "delta", "from": old, "seq": seq, "add": list(add), "remove": list(remove)})

    def listed(self):
        return sorted((self.state / "deprecation_list").read_text().split("\n")[:-1]) if (self.state / "deprecation_list").exists() else []

    def test_a_recorded_signed_status_is_never_replayed_even_at_the_same_list_number(self):
        self.queue(self.status("ok", list_seq=0))
        self.assertEqual(self.run_script().returncode, 0)
        nonce = self.calls()[0][1]["nonce"]
        self.assertRegex(nonce, "^[0-9a-f]{32}$")
        recorded = self.status("ok", list_seq=0, nonce=nonce)  # signed by hams.com for that earlier request
        for stale in (recorded, self.status("disabled", reason="r", list_seq=0, nonce=None), self.status("disabled", reason="other router", list_seq=0, nonce="f" * 32)):
            self.queue(stale)
            self.assertEqual(self.run_script().returncode, 4, "a signed status that does not echo this request's nonce is no information")
            self.assertFalse((self.state / "disabled").exists())
            self.assertEqual([a for a in self.actions() if a.startswith("ifdown")], [])
        self.queue(self.status("disabled", reason="r", list_seq=0))
        self.assertEqual(self.run_script().returncode, 0)
        self.queue(recorded)  # the recorded "ok" must not switch a router back on that hams.com disabled
        self.assertEqual(self.run_script().returncode, 4)
        self.assertTrue((self.state / "disabled").exists())
        self.assertNotIn("ifup wgtest", self.actions())
        nonces = set()
        for _i in range(3):
            self.queue("FAIL")
            self.run_script()
        nonces = {call[1]["nonce"] for call in self.calls()}
        self.assertEqual(len(nonces), len(self.calls()), "a fresh nonce on every request")

    def test_deprecation_full_then_delta_with_removal_and_local_enforcement(self):
        self.queue(self.status(list_seq=2), self.full(2, ENTRY_A))
        self.assertEqual(self.run_script().returncode, 0)
        self.assertEqual(self.calls()[1], ("https://portal.example/api/ipv6/deprecations", {"token": "tok_en-1", "have_seq": 0, "have_time": self.calls()[1][1]["have_time"]}))
        self.assertIn("wg set wgtest peer %s remove" % ENTRY_A["key"], self.actions(), "the peer is evicted")
        self.assertIn("ip -6 route replace unreachable 2001:db8:ab00:30::/60", self.actions(), "its prefix is dropped")
        self.assertEqual((self.state / "deprecation_seq").read_text().strip(), "2")
        self.queue(self.status(list_seq=3), self.delta(2, 3, add=[ENTRY_B], remove=[ENTRY_A["key"]]))
        self.assertEqual(self.run_script().returncode, 0)
        self.assertEqual(self.calls()[3][1]["have_seq"], 2, "only the delta since the held sequence number is asked for")
        self.assertEqual(self.listed(), ["%s 2001:db8:ab00:40::/60,2001:db8:ab01::/48" % ENTRY_B["key"]], "removal applied, addition kept")
        self.assertIn("ip -6 route del unreachable 2001:db8:ab00:30::/60", self.actions(), "a removal lifts the block")
        self.assertIn("ip -6 route replace unreachable 2001:db8:ab01::/48", self.actions())

    def test_revoked_member_certificates_are_kept_for_the_mtls_check_and_never_touch_wireguard(self):
        cert = {"type": "revoked_member_cert", "key": "abcdef", "issuer_sha256": "a1" * 32, "revoked_at": "2026-11-20T12:00:00Z", "reason": "key_compromise"}
        self.queue(self.status(list_seq=2), self.full(2, ENTRY_A, cert))
        self.assertEqual(self.run_script().returncode, 0)
        self.assertEqual(self.listed(), sorted(["%s 2001:db8:ab00:30::/60" % ENTRY_A["key"], "cert:%s:abcdef " % ("a1" * 32)]))
        self.assertFalse([a for a in self.actions() if "abcdef" in a], "a certificate serial is never given to wg or ip")
        self.assertNotIn("hams-node-mtls -s %s apply" % self.state, self.actions(), "management is not under mtls here")
        (self.state / "mtls").mkdir()
        (self.state / "mtls" / "nginx.conf").write_text("x")
        self.queue(self.status(list_seq=3), self.delta(2, 3, remove=["abcdef"]))
        self.assertEqual(self.run_script().returncode, 0)
        self.assertIn("hams-node-mtls -s %s apply" % self.state, self.actions(), "the front end is told to re-read the list")
        self.assertEqual(self.listed(), ["%s 2001:db8:ab00:30::/60" % ENTRY_A["key"]], "a delta removal lifts the certificate entry")

    def test_a_revoked_member_certificate_tells_hams_node_ssh_to_drop_its_key_but_only_when_ssh_keys_are_kept(self):
        cert = {"type": "revoked_member_cert", "key": "abcdef", "issuer_sha256": "a1" * 32, "revoked_at": "2026-11-20T12:00:00Z", "reason": "key_compromise"}
        self.queue(self.status(list_seq=2), self.full(2, cert))
        self.assertEqual(self.run_script().returncode, 0)
        self.assertNotIn("hams-node-ssh -s %s apply" % self.state, self.actions())
        (self.state / "ssh_keys").write_text("abcdef ecdsa-sha2-nistp256 AAAA\n")
        self.queue(self.status(list_seq=3), self.delta(2, 3, add=[dict(cert, key="123456")]))
        self.assertEqual(self.run_script().returncode, 0)
        self.assertIn("hams-node-ssh -s %s apply" % self.state, self.actions())

    def test_a_gap_a_replay_and_a_bad_signature_are_refused_and_a_gap_asks_for_the_full_list(self):
        self.queue(self.status(list_seq=2), self.full(2, ENTRY_A))
        self.run_script()
        self.queue(self.status(list_seq=9), self.delta(5, 9, remove=[ENTRY_A["key"]]), self.full(9, ENTRY_B))
        self.assertEqual(self.run_script().returncode, 0)
        asked = [c[1]["have_seq"] for c in self.calls() if c[0].endswith("deprecations")]
        self.assertEqual(asked, [0, 2, 0], "a delta that does not line up makes the router ask for the full list")
        self.assertEqual(self.listed(), ["%s 2001:db8:ab00:40::/60,2001:db8:ab01::/48" % ENTRY_B["key"]])
        before = self.listed()
        self.queue(self.status(list_seq=10), self.delta(2, 10, remove=[ENTRY_B["key"]]), self.delta(2, 10, remove=[ENTRY_B["key"]]))
        self.assertEqual(self.run_script().returncode, 4, "a replayed old delta never matches the held number, and the full-list retry is a delta too: refused")
        self.assertEqual(self.listed(), before)
        forged = Signer().reply({"kind": "full", "seq": 11, "entries": []})
        self.queue(self.status(list_seq=11), forged)
        self.assertEqual(self.run_script().returncode, 4, "a wrongly signed list is refused")
        self.assertEqual(self.listed(), before)

    def test_a_full_list_with_a_lower_seq_is_refused_logged_and_the_held_list_kept(self):
        self.queue(self.status(list_seq=5), self.full(5, ENTRY_A))
        self.run_script()
        before = self.listed()
        self.queue(self.status(list_seq=6), self.full(3, ENTRY_B), self.full(3, ENTRY_B))
        r = self.run_script()
        self.assertEqual(r.returncode, 4)
        self.assertIn("seq 3 lower than the held seq 5", r.stderr)
        self.assertEqual(self.listed(), before)

    def test_a_disabled_router_does_not_fetch_the_list(self):
        self.queue(self.status("disabled", reason="r", list_seq=7))
        self.run_script()
        self.assertEqual([c[0] for c in self.calls()], ["https://portal.example/api/ipv6/status"])

    def neighbour(self, *rounds):
        """A second router that already holds the list, got from the same (signing) hams.com; returns its state directory."""
        other = self.root / "neighbour"
        other.mkdir()
        for name in ("device_token", "deprecation.pub"):
            (other / name).write_text((self.state / name).read_text())
        saved = self.state
        self.state = other
        try:
            for replies in rounds:
                self.queue(*replies)
                self.assertEqual(self.run_script().returncode, 0)
        finally:
            self.state = saved
        return other

    def gossip(self, neighbour, address="2001:db8:ab00:30::1"):
        (self.state / "gossip_neighbours").write_text(address + "\n")
        self.env["NEIGHBOUR"] = str(neighbour)
        (self.fake / "replies").write_text("")
        return self.run_script("gossip")

    def test_a_neighbour_hands_over_the_signed_chain_with_hams_com_unreachable(self):
        other = self.neighbour((self.status(list_seq=2), self.full(2, ENTRY_A)), (self.status(list_seq=3), self.delta(2, 3, add=[ENTRY_B])))
        self.assertEqual(len((other / "deprecation_chain").read_text().splitlines()), 2, "the full list and the delta after it are kept as signed")
        (self.fake / "actions").write_text("")
        (self.fake / "calls").unlink()
        self.assertEqual(self.gossip(other).returncode, 0)
        self.assertEqual((self.state / "deprecation_seq").read_text().strip(), "3")
        self.assertEqual(self.listed(), sorted(["%s 2001:db8:ab00:30::/60" % ENTRY_A["key"], "%s 2001:db8:ab00:40::/60,2001:db8:ab01::/48" % ENTRY_B["key"]]))
        self.assertIn("wg set wgtest peer %s remove" % ENTRY_A["key"], self.actions(), "the rogue peer is evicted without hams.com")
        self.assertIn("socat -T5 -b 65536 - UDP6:[2001:db8:ab00:30::1]:8444", self.actions())
        self.assertFalse((self.fake / "calls").exists(), "hams.com was never asked")
        before = (self.state / "deprecation_chain").read_text()
        self.assertEqual(self.gossip(other).returncode, 0)
        self.assertEqual((self.state / "deprecation_chain").read_text(), before, "an up to date router is sent nothing and keeps the chain")

    def test_gossip_refuses_wrong_signatures_replays_and_gaps(self):
        other = self.neighbour((self.status(list_seq=2), self.full(2, ENTRY_A)))
        self.assertEqual(self.gossip(other).returncode, 0)
        self.assertEqual(self.listed(), ["%s 2001:db8:ab00:30::/60" % ENTRY_A["key"]])
        forger = Signer()
        fake = json.loads(forger.reply({"kind": "full", "seq": 9, "entries": []}))["result"]
        evil = self.root / "evil"
        evil.mkdir()
        (evil / "deprecation_seq").write_text("9\n")
        (evil / "deprecation_chain").write_text("full 0 %s %s\n" % (fake["payload"], fake["signature"]))
        self.gossip(evil)
        gap = json.loads(self.delta(5, 7, remove=[ENTRY_A["key"]]))["result"]
        (evil / "deprecation_chain").write_text("delta 5 %s %s\n" % (gap["payload"], gap["signature"]))
        self.gossip(evil)
        old = json.loads(self.full(1))["result"]
        (evil / "deprecation_chain").write_text("full 0 %s %s\n" % (old["payload"], old["signature"]))
        self.gossip(evil)
        self.assertEqual((self.state / "deprecation_seq").read_text().strip(), "2", "forged, gapped and older documents change nothing")
        self.assertEqual(self.listed(), ["%s 2001:db8:ab00:30::/60" % ENTRY_A["key"]])

    def serve(self, state, text, peer="2001:db8::7"):
        return subprocess.run(["sh", str(SCRIPT), "-s", str(state), "serve"], input=text, env=dict(self.env, SOCAT_PEERADDR=peer), capture_output=True, text=True, timeout=30).stdout

    def serve_with_cookie(self, state, text, peer="2001:db8::7"):
        """The request as the real asker sends it: a first request, the cookie it is answered with, then the request again with the cookie."""
        first = self.serve(state, text, peer).split()
        return self.serve(state, text.rstrip("\n") + " " + first[1] + "\n", peer) if first[:1] == ["HAMS-COOKIE"] else ""

    def test_serve_answers_a_request_without_a_cookie_only_with_a_short_cookie(self):
        other = self.neighbour((self.status(list_seq=2), self.full(2, ENTRY_A)))
        out = self.serve(other, "HAMS-GOSSIP 0\n")
        self.assertRegex(out, r"^HAMS-COOKIE [0-9a-f]{12}\n$")
        self.assertLessEqual(len(out), 2 * len("HAMS-GOSSIP 0\n"))
        self.assertEqual(self.serve(other, "HAMS-GOSSIP 0 000000000000\n"), "")
        cookie = out.split()[1]
        self.assertEqual(self.serve(other, "HAMS-GOSSIP 0 %s\n" % cookie), (other / "deprecation_chain").read_text())
        self.assertEqual(self.serve(other, "HAMS-GOSSIP 0 %s\n" % cookie, peer="2001:db8::8"), "", "the cookie is for one source address")

    def test_first_requests_at_once_get_the_same_cookie(self):
        # The secret is made once: two children that find none must not each make their own.
        other = self.neighbour((self.status(list_seq=2), self.full(2, ENTRY_A)))
        self.assertFalse((other / "gossip_secret").exists())
        with concurrent.futures.ThreadPoolExecutor(24) as pool:
            cookies = set(pool.map(lambda _: self.serve(other, "HAMS-GOSSIP 0\n"), range(48)))
        self.assertEqual(len(cookies), 1, cookies)
        self.assertRegex(cookies.pop(), r"^HAMS-COOKIE [0-9a-f]{12}\n$")

    def test_serve_sends_only_when_newer_and_ignores_anything_else(self):
        other = self.neighbour((self.status(list_seq=2), self.full(2, ENTRY_A)))
        run = lambda text: self.serve_with_cookie(other, text)
        self.assertEqual(run("HAMS-GOSSIP 2\n"), "")
        self.assertEqual(run("GET / HTTP/1.0\n"), "")
        self.assertEqual(run("HAMS-GOSSIP 0\n"), (other / "deprecation_chain").read_text())

    def test_serve_sends_the_chain_from_the_delta_after_the_asker_so_a_long_chain_gets_through(self):
        other = self.root / "long"
        other.mkdir()
        (other / "deprecation_seq").write_text("130\n")
        lines = ["full 0 AAAA BBBB"] + ["delta %d D%d S%d" % (n, n + 1, n + 1) for n in range(1, 130)]
        (other / "deprecation_chain").write_text("\n".join(lines) + "\n")
        run = lambda text: self.serve_with_cookie(other, text)
        self.assertEqual(run("HAMS-GOSSIP 100\n").splitlines(), lines[100:], "the asker holds 100: it is sent what follows, not the first 60 lines again")
        self.assertEqual(run("HAMS-GOSSIP 0\n").splitlines(), lines[:60], "a number the chain does not pass through gets the chain from its full list, 60 lines at most")

    def test_peers_of_the_on_demand_daemon_are_asked_at_their_router_address(self):
        other = self.neighbour((self.status(list_seq=2), self.full(2, ENTRY_A)))
        (self.state / "peers").write_text("PK 2001:db8:ab00:50 2001:db8:ab00:50::/60 192.0.2.7:51820\n")
        self.env["NEIGHBOUR"] = str(other)
        self.assertEqual(self.run_script("gossip").returncode, 0)
        self.assertIn("socat -T5 -b 65536 - UDP6:[2001:db8:ab00:50::1]:8444", self.actions())

    def test_start_and_stop_manage_one_cron_line_every_two_minutes(self):
        self.assertEqual(self.run_script("start").returncode, 0)
        self.assertEqual(self.run_script("start").returncode, 0)
        self.assertEqual(self.cron.read_text().splitlines(), ["*/2 * * * * /usr/sbin/hams-node-status run", "*/2 * * * * /usr/sbin/hams-node-status gossip"])
        self.assertEqual(self.run_script("stop").returncode, 0)
        self.assertEqual(self.cron.read_text(), "")


if __name__ == "__main__":
    unittest.main()
