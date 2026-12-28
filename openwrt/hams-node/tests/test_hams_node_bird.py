# SPDX-License-Identifier: GPL-2.0-or-later
"""Tests for hams-node-bird with a stand-in for uci (reads KEY=VALUE lines)."""

import re
import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
SCRIPT = HERE.parent / "files" / "usr" / "sbin" / "hams-node-bird"
UCI = '#!/bin/sh\nkey=${3#hams_node_bird.main.}\ngrep "^$key=" "$FAKE/uci" | head -n 1 | cut -d= -f2-\n'
BASE = {"enabled": "1", "asn": "4200000001", "prefix": "2001:db8:ab00::/40", "prefix60": "2001:db8:ab00:10::/60", "serial": "16909060",
        "rf_live": "0", "server": "2001:db8:ab00::1 2001:db8:ab00::2"}


class BirdTests(unittest.TestCase):
    def render(self, secret="s3cret", deprecated="", **over):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = pathlib.Path(tmp.name)
        (root / "bin").mkdir()
        (root / "bin" / "uci").write_text(UCI)
        (root / "bin" / "uci").chmod(0o755)
        (root / "deplist").write_text(deprecated)
        cfg = dict(BASE, secret_file=str(root / "secret"), **over)
        (root / "uci").write_text("".join("%s=%s\n" % kv for kv in cfg.items()))
        if secret is not None:
            (root / "secret").write_text(secret + "\n")
        out = root / "bird.conf"
        env = dict(os.environ, PATH="%s:%s" % (root / "bin", os.environ["PATH"]), FAKE=str(root), HAMS_NODE_DEPRECATION_LIST=str(root / "deplist"))
        result = subprocess.run(["sh", str(SCRIPT), "render", str(out)], env=env, capture_output=True, text=True)
        return result, (out.read_text() if out.exists() else None), out

    def test_every_session_has_an_import_limit_that_restarts_it(self):
        result, conf, out = self.render(neighbor="4200000007,fe80::7,rf0,2001:db8:ab00:70::/60")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(conf.count("import limit 20000 action restart;"), 2)  # the two route servers
        self.assertNotIn("import limit 64", conf)  # no RF neighbour sessions

    def test_bgp_routes_have_a_higher_kernel_metric_than_the_link_state_routes(self):
        # link-state routes (hams-node-linkstate, option metric) win while they exist; BGP stays the fallback (HAM-0024 section 14)
        _, conf, _ = self.render()
        bird_metric = int(re.search(r"protocol kernel \{\s*metric (\d+);", conf).group(1))
        linkstate = (pathlib.Path(__file__).resolve().parents[2] / "hams-node-linkstate/files/etc/config/hams_node_linkstate").read_text()
        self.assertGreater(bird_metric, int(re.search(r"option metric '(\d+)'", linkstate).group(1)))

    def test_first_member_router_id_is_not_zero(self):
        result, conf, out = self.render(serial="0")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("router id 255.255.255.255;", conf)

    def test_sessions_and_filters_match_the_router_config_format(self):
        result, conf, out = self.render()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("router id 1.2.3.4;", conf)
        self.assertIn("route 2001:db8:ab00:10::/60 unreachable;", conf)
        self.assertEqual(conf.count("protocol bgp hams_rs"), 2)
        self.assertIn("local 2001:db8:ab00:10::1 as 4200000001;", conf)
        self.assertIn("neighbor 2001:db8:ab00::1 as 4200000000;", conf)
        self.assertIn("neighbor 2001:db8:ab00::2 as 4200000000;", conf)
        self.assertNotIn("password", conf)
        self.assertNotIn("authentication", conf)  # the tunnel authenticates the peer; the OpenWrt kernel has no TCP-MD5
        self.assertIn("net ~ [2001:db8:ab00:10::/60{60,64}]", conf)
        self.assertEqual(oct(out.stat().st_mode & 0o777), "0o600")

    def test_rf_first_local_pref(self):
        _, conf, _ = self.render()
        self.assertIn("bgp_large_community ~ [(4200000000, 1, 1)] then bgp_local_pref = 200; else bgp_local_pref = 100;", conf)

    def test_own_routes_tagged_only_while_rf_live(self):
        self.assertNotIn("bgp_large_community.add", self.render(rf_live="0")[1])
        self.assertIn("bgp_large_community.add((4200000000, 1, 1));", self.render(rf_live="1")[1])

    def test_disabled_or_no_servers_writes_nothing(self):
        for over in ({"enabled": "0"}, {"server": ""}):
            result, conf, _ = self.render(**over)
            self.assertEqual(result.returncode, 0)
            self.assertIsNone(conf)

    def test_bad_input_refused(self):
        for over in ({"asn": "4200000001; evil"}, {"server": "2001:db8::1 x;y"}, {"prefix60": "2001:db8:ab00:10::/48"}):
            result, conf, _ = self.render(**over)
            self.assertNotEqual(result.returncode, 0, over)
            self.assertIsNone(conf)

    def test_route_server_sessions_need_no_secret_file(self):
        for secret in (None, 'a"b'):
            result, conf, _ = self.render(secret=secret)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(conf.count("protocol bgp hams_rs"), 2)
            self.assertNotIn("a\"b", conf)

    def test_there_is_no_bgp_between_nodes_and_no_ipsec(self):
        # hub-to-hub and RF-island routing is the link-state router (HAM-0024 section 10); a neighbor setting is not read
        result, conf, _ = self.render(neighbor="4200000007,fe80::7,rf0,2001:db8:ab00:70::/60")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn("hams_rf", conf)
        self.assertNotIn("fe80::7", conf)
        self.assertEqual(conf.count("protocol bgp hams_rs"), 2)
        self.assertNotIn("bgp_local_pref = 300", conf)
        # only the route-server mode is left: no neighbours-only render, no `ah` mode
        self.assertIsNone(self.render(server="", neighbor="4200000007,fe80::7,rf0,2001:db8:ab00:70::/60")[1])
        text = SCRIPT.read_text()
        self.assertNotIn("xfrm", text)
        self.assertNotIn("proto ah", text)
        self.assertEqual(subprocess.run(["sh", str(SCRIPT), "ah", "apply"], capture_output=True, text=True).returncode, 2)

    @unittest.skipUnless(shutil.which("bird") or os.path.exists("/usr/sbin/bird"), "bird is not installed")
    def test_bird_parses_the_generated_file(self):
        bird = shutil.which("bird") or "/usr/sbin/bird"
        for over in ({"rf_live": "0"}, {"rf_live": "1"}):
            result, conf, out = self.render(**over)
            self.assertEqual(result.returncode, 0, result.stderr)
            parsed = subprocess.run([bird, "-p", "-c", str(out)], capture_output=True, text=True)
            self.assertEqual(parsed.returncode, 0, parsed.stdout + parsed.stderr)

    # What the route server (ham_ipv6net/client/route_server.py member_session, with a /40 on its tunnel interface) runs for this node.
    RS_CONF = """router id 192.0.2.1;
protocol device {
}
protocol bgp m1 {
    local 2001:db8:ab00::1 as 4200000000;
    neighbor 2001:db8:ab00:10::1 as 4200000001;
    rs client;
    passive;
    ipv6 {
        import filter { if net ~ [2001:db8:ab00:10::/60{60,64}] && bgp_path.len = 1 && bgp_path.first = 4200000001 then accept; reject; };
        export all;
    };
}
"""
    SESSION = """set -e
unshare -n sleep 40 & P=$!
sleep 1
ip link add vn type veth peer name vr; ip link set vr netns $P
ip link set lo up; ip link set vn up
ip -6 addr add 2001:db8:ab00:10::1/128 dev vn nodad
ip -6 route add 2001:db8:ab00::/40 dev vn
NS="nsenter -t $P -n"
$NS ip link set lo up; $NS ip link set vr up
$NS ip -6 addr add 2001:db8:ab00::1/40 dev vr nodad
$NS timeout 30 {bird} -f -c rs.conf -s rs.ctl 2>rs.log &
timeout 30 {bird} -f -c node.conf -s n.ctl 2>n.log &
for i in $(seq 40); do
    {birdc} -s n.ctl show protocols hams_rs1 2>/dev/null | grep -q Established && break
    sleep 1
done
{birdc} -s n.ctl show protocols hams_rs1
{birdc} -s n.ctl show route
$NS {birdc} -s rs.ctl show route
"""

    @unittest.skipUnless(shutil.which("bird") or os.path.exists("/usr/sbin/bird"), "bird is not installed")
    def test_the_node_establishes_a_session_with_a_route_server_and_announces_its_prefix(self):
        """Two BIRDs in two network namespaces joined by a veth (inside `unshare -Urn`): the node's rendered file against a route server."""
        bird = shutil.which("bird") or "/usr/sbin/bird"
        birdc = os.path.join(os.path.dirname(bird), "birdc")
        result, conf, out = self.render(server="2001:db8:ab00::1")
        self.assertEqual(result.returncode, 0, result.stderr)
        work = out.parent
        (work / "node.conf").write_text(conf)
        (work / "rs.conf").write_text(self.RS_CONF)
        (work / "run.sh").write_text(self.SESSION.format(bird=bird, birdc=birdc))
        done = subprocess.run(["unshare", "-Urn", "sh", "run.sh"], cwd=work, capture_output=True, text=True, timeout=120)
        self.assertIn("Established", done.stdout, done.stdout + done.stderr + (work / "n.log").read_text())
        self.assertEqual(done.stdout.count("2001:db8:ab00:10::/60"), 2, done.stdout)  # the node's own, and the one the server learned


if __name__ == "__main__":
    unittest.main()
