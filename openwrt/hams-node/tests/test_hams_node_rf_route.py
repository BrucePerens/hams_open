# SPDX-License-Identifier: GPL-2.0-or-later
"""Tests for hams-node-rf-route with a recording stand-in for `ip`: RF routes are preferred (lower metric), tunnel routes are the
backup and the only routes in the tunnel-only table that marked (end-to-end encrypted) traffic uses, and nothing happens without prefixes."""

import os
import pathlib
import subprocess
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
SCRIPT = HERE.parent / "files" / "usr" / "sbin" / "hams-node-rf-route"
sys.path.insert(0, str(HERE.parents[2] / "ham_tls"))
import ham_boundary  # noqa: E402

P1, P2 = "2001:db8:ab40::/60", "2001:db8:ab50::/60"


class RfRouteTests(unittest.TestCase):
    def run_script(self, link_type, prefixes, iface="br-rf0", action="apply", deplist=None, fw=True):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = pathlib.Path(tmp.name)
        log = root / "calls"
        fake = root / "bin" / "ip"
        fake.parent.mkdir()
        fake.write_text('#!/bin/sh\necho "$*" >> "%s"\n' % log)
        fake.chmod(0o755)
        if fw:  # hams-node-fw, the registry that puts a radio into zone hamrf and the boundary's set of RF interfaces
            (fake.parent / "hams-node-fw").write_text("#!/bin/sh\nexit 0\n")
            (fake.parent / "hams-node-fw").chmod(0o755)
        src = root / "prefixes"
        src.write_text(prefixes)
        env = dict(os.environ, PATH="%s:%s" % (fake.parent, os.environ["PATH"]), HAMS_NODE_DEPRECATION_LIST=str(root / "deprecation_list"))
        if deplist is not None:
            (root / "deprecation_list").write_text(deplist)
        result = subprocess.run(["sh", str(SCRIPT), action, iface, link_type, str(src)], env=env, capture_output=True, text=True)
        return result, (log.read_text().splitlines() if log.exists() else [])

    def test_a_deprecated_prefix_gets_no_route_over_rf_or_the_tunnel(self):
        for link in ("rf", "internet"):
            result, calls = self.run_script(link, "%s\n%s\n" % (P1, P2), deplist="KEYAAAA %s,2001:db8:ffff::/48\n" % P1)
            self.assertFalse([c for c in calls if P1 in c], link)
            self.assertTrue([c for c in calls if P2 in c], link)

    def test_rf_routes_get_the_low_metric_and_never_enter_the_tunnel_table(self):
        result, calls = self.run_script("rf", "# members\n%s\n%s\n" % (P1, P2))
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(calls, ["-6 route replace %s dev br-rf0 metric 100" % P1, "-6 route replace %s dev br-rf0 metric 100" % P2])

    def test_tunnel_routes_are_the_backup_and_fill_the_tunnel_only_table(self):
        result, calls = self.run_script("internet", P1 + "\n", iface="wg-hams")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(calls, [
            "-6 route replace %s dev wg-hams metric 200" % P1,
            "-6 route replace %s dev wg-hams table 197" % P1,
            "-6 route replace unreachable %s table 197 metric 4096" % P1,
            "-6 rule del fwmark 151 lookup 197 priority 89",
            "-6 rule add fwmark 151 lookup 197 priority 89",
        ])

    def test_the_tunnel_only_table_refuses_our_prefixes_but_has_no_unreachable_default(self):
        # a marked packet for our network with no tunnel route must not fall through to the main table's RF route, but marked traffic is every
        # TLS/SSH/QUIC flow: one to the public internet must miss table 197 and use the main table. An `unreachable default` in 197 refused all of it
        # (verified in a netns: `ip -6 route get 2001:4860::1 mark 151` answered "No route to host").
        result, calls = self.run_script("internet", P1 + "\n", iface="wg-hams")
        self.assertFalse([c for c in calls if "default" in c], calls)
        self.assertIn("-6 route replace unreachable %s table 197 metric 4096" % P1, calls)

    def test_tunnel_down_fails_closed_marked_traffic_stays_refused(self):
        # with the tunnel down the tunnel route goes, but the refusal and the mark rule stay: encrypted traffic never falls back to the RF route
        result, calls = self.run_script("internet", P1 + "\n", iface="wg-hams", action="down")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("-6 route del %s dev wg-hams table 197" % P1, calls)
        self.assertFalse([c for c in calls if "unreachable" in c or c.startswith("-6 rule")], calls)

    def test_the_boundary_mark_is_the_one_the_rule_matches(self):
        mark = ham_boundary.DEFAULTS["tunnel_mark"]
        self.assertEqual(mark, 151)
        self.assertIn("meta mark set %d" % mark, ham_boundary.render_ruleset())

    def test_down_removes_the_routes(self):
        result, calls = self.run_script("rf", P1 + "\n", action="down")
        self.assertEqual((result.returncode, calls), (0, ["-6 route del %s dev br-rf0 metric 100" % P1]))

    def test_nothing_is_done_without_prefixes(self):
        for kind in ("rf", "internet"):
            result, calls = self.run_script(kind, "# none yet\n\n")
            self.assertEqual((result.returncode, calls), (0, []))

    def test_an_rf_route_is_refused_when_the_radio_cannot_join_the_boundary(self):
        # without hams-node-fw the interface would reach RF outside zone hamrf and the Part 97 boundary's set of RF interfaces
        result, calls = self.run_script("rf", P1 + "\n", fw=False)
        self.assertEqual((result.returncode, calls), (1, []))
        self.assertIn("hams-node-fw", result.stderr)
        result, calls = self.run_script("rf", P1 + "\n")
        self.assertEqual(result.returncode, 0, result.stderr)
        # tunnel routes and taking a route down do not need it
        self.assertEqual(self.run_script("internet", P1 + "\n", fw=False)[0].returncode, 0)
        self.assertEqual(self.run_script("rf", P1 + "\n", action="down", fw=False)[0].returncode, 0)

    def test_unknown_link_type_and_bad_input_are_refused(self):
        result, calls = self.run_script("gre", P1 + "\n")
        self.assertEqual((result.returncode, calls), (1, []))
        result, calls = self.run_script("rf", "2001:db8::/60; reboot\n")
        self.assertEqual((result.returncode, calls), (1, []))
        result, calls = self.run_script("rf", P1 + "\n", iface="a b")
        self.assertEqual((result.returncode, calls), (1, []))


if __name__ == "__main__":
    unittest.main()
