# SPDX-License-Identifier: GPL-2.0-or-later
"""hams-ssh-certs peer with a hub-issued router certificate (HAM-0026 section 4): accepted from the hub this node is attached to, refused from another hub, when listed
on the hub's revocation file, when expired (by the clock, or by the hub's time for a node with no clock), when the hub certificate may not issue or was revoked by
hams.com; no list held means not revoked. Throwaway CA, openssl command line only."""

import datetime
import pathlib
import subprocess
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import test_throwaway_ca as ca_mod  # noqa: E402
from test_hams_ssh_certs import key_hex  # noqa: E402

SCRIPT = HERE.parent / "hams-ssh-certs"
NOW = datetime.datetime.now(datetime.timezone.utc)
DAY = datetime.timedelta(days=1)


class HubIssued(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = pathlib.Path(self.tmp.name)
        self.ca = ca_mod.ThrowawayCA(self.root / "ca")
        self.crl = self.ca.crl()
        self.passwd = self.root / "passwd"
        self.passwd.write_text("")
        self.hub, self.hub_key = self.ca.issue("hub", callsign="K6BP", policy=ca_mod.POLICY_HUB, hub="K6BP")
        self.hub2, self.hub2_key = self.ca.issue("hub2", callsign="N0CALL", policy=ca_mod.POLICY_HUB, hub="N0CALL")
        self.router, _ = self.ca.issue_under("router", self.hub, self.hub_key, "KJ6NEW", "K6BP", 0x0ABC)

    def chain(self, *certs):
        return "".join(c.read_text() for c in certs)

    def peer(self, presented, attached="K6BP", revoked=None, hub_time=None, offered=None, user="kj6new", crl=None):
        args = ["sh", str(SCRIPT), "-a", str(self.ca.anchors), "-i", str(self.ca.intermediates), "-r", str(crl or self.crl), "-p", str(self.passwd)]
        if attached:
            args += ["-H", attached]
        if revoked is not None:
            args += ["-R", str(revoked)]
        args += ["peer", "server", user]
        if offered is not None:
            args += list(key_hex(offered))
        env = {"PATH": "/usr/bin:/bin"}
        if hub_time is not None:
            env["HAMS_SSH_HUB_TIME"] = str(hub_time)
        return subprocess.run(args, input=presented, capture_output=True, text=True, env=env)

    def revoked_file(self, *serials):
        f = self.root / "hub-revoked"
        f.write_text("hamlink-hub-revoked 1\n" + "".join(f"revoked {s}\n" for s in serials))
        return f

    def test_accepted_from_the_hub_this_node_is_attached_to_with_no_list_held(self):
        result = self.peer(self.chain(self.router, self.hub), offered=self.router)
        self.assertEqual(result.returncode, 0, result.stderr)
        # and with a list that does not name it
        result = self.peer(self.chain(self.router, self.hub), revoked=self.revoked_file("0abd"), offered=self.router)
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_refused_from_another_hub_or_when_attached_to_none(self):
        self.assertNotEqual(self.peer(self.chain(self.router, self.hub), attached="N0CALL").returncode, 0)
        self.assertNotEqual(self.peer(self.chain(self.router, self.hub), attached=None).returncode, 0)
        other, _ = self.ca.issue_under("other", self.hub2, self.hub2_key, "KJ6NEW", "N0CALL", 0x0ABD)
        self.assertNotEqual(self.peer(self.chain(other, self.hub2), attached="K6BP").returncode, 0)
        # the router certificate shown with the other hub's certificate does not verify under that key
        self.assertNotEqual(self.peer(self.chain(self.router, self.hub2)).returncode, 0)
        # no hub certificate in the chain
        self.assertNotEqual(self.peer(self.chain(self.router)).returncode, 0)

    def test_refused_when_listed_on_the_hubs_revocation_file(self):
        result = self.peer(self.chain(self.router, self.hub), revoked=self.revoked_file("0abc"))
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("revoked by hub K6BP", result.stderr)
        # a missing or empty file means nothing is revoked
        self.assertEqual(self.peer(self.chain(self.router, self.hub), revoked=self.root / "absent").returncode, 0)

    def test_expired_by_the_clock_and_judged_by_the_hubs_time_when_given(self):
        # the hub certificate is judged at the hub's time too, so it is valid then (the throwaway root only starts today, so the window is ahead)
        hub, hub_key = self.ca.issue("oldhub", callsign="K6BP", policy=ca_mod.POLICY_HUB, hub="K6BP", start=NOW - DAY, end=NOW + 15 * DAY)
        old, _ = self.ca.issue_under("old", hub, hub_key, "KJ6NEW", "K6BP", 0x0AC0, start=NOW + 5 * DAY, end=NOW + 10 * DAY)
        self.assertNotEqual(self.peer(self.chain(old, hub)).returncode, 0)
        # a node whose clock is wrong takes the hub's time from its messages
        in_window = int((NOW + 7 * DAY).timestamp())
        self.assertEqual(self.peer(self.chain(old, hub), hub_time=in_window).returncode, 0)
        self.assertNotEqual(self.peer(self.chain(self.router, self.hub), hub_time=in_window).returncode, 0, "not yet valid at that time")

    def test_the_hub_certificate_must_be_allowed_to_issue_and_must_not_be_revoked(self):
        plain, plain_key = self.ca.issue("plainhub", callsign="K6BP", hub="K6BP")
        r, _ = self.ca.issue_under("r2", plain, plain_key, "KJ6NEW", "K6BP", 0x0AC1)
        self.assertNotEqual(self.peer(self.chain(r, plain)).returncode, 0)
        self.ca.revoke(self.hub)
        self.assertNotEqual(self.peer(self.chain(self.router, self.hub), crl=self.ca.crl("crl2.pem")).returncode, 0)

    def test_the_login_and_the_key_still_have_to_match(self):
        self.assertNotEqual(self.peer(self.chain(self.router, self.hub), user="w1aw").returncode, 0)
        other, _ = self.ca.issue_under("o", self.hub, self.hub_key, "KJ6NEW", "K6BP", 0x0AC2)
        self.assertNotEqual(self.peer(self.chain(self.router, self.hub), offered=other).returncode, 0)

    def test_a_certificate_without_the_hub_extension_is_checked_as_before(self):
        cert, _ = self.ca.issue("plain", callsign="KJ6NEW")
        self.assertEqual(self.peer(cert.read_text(), attached=None).returncode, 0)

    def test_bughunt_a_clockless_node_judges_the_hub_certificate_at_the_hubs_time_too(self):
        # the hub's time is in the future of this node's (wrong) clock: both certificates are valid then, so the peer is accepted
        start, end = NOW + 10 * DAY, NOW + 100 * DAY
        hub, hub_key = self.ca.issue("futurehub", callsign="K6BP", policy=ca_mod.POLICY_HUB, hub="K6BP", start=start, end=end)
        router, _ = self.ca.issue_under("futurer", hub, hub_key, "KJ6NEW", "K6BP", 0x0AC9, start=start, end=end)
        at = int((NOW + 20 * DAY).timestamp())
        result = self.peer(self.chain(router, hub), hub_time=at)
        self.assertEqual(result.returncode, 0, result.stderr)
        # and an expired hub certificate is refused at the hub's time even when this node's clock still has it valid
        hub2, hub2_key = self.ca.issue("shorthub", callsign="K6BP", policy=ca_mod.POLICY_HUB, hub="K6BP", days=5)
        router2, _ = self.ca.issue_under("shortr", hub2, hub2_key, "KJ6NEW", "K6BP", 0x0ACA)
        late = int((NOW + 30 * DAY).timestamp())
        self.assertNotEqual(self.peer(self.chain(router2, hub2), hub_time=late).returncode, 0)

    def test_bughunt_hostile_hub_callsign_runs_nothing(self):
        evil = "K6BP;`touch PWN`;touch PWN2"
        hub, hub_key = self.ca.issue("evilhub", callsign="K6BP", policy=ca_mod.POLICY_HUB, hub=evil)
        router, _ = self.ca.issue_under("evilr", hub, hub_key, "KJ6NEW", evil, 0x0ACB)
        result = self.peer(self.chain(router, hub), attached=evil)
        self.assertFalse((pathlib.Path.cwd() / "PWN").exists() or (self.root / "PWN").exists() or (self.root / "PWN2").exists())
        self.assertNotIn("PWN", result.stdout)


if __name__ == "__main__":
    unittest.main()
