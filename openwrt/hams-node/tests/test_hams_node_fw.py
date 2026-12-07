# SPDX-License-Identifier: GPL-2.0-or-later
"""Tests for hams-node-fw (firewall zones, rf interface registry) and its use by hams-node-wg, with a stand-in for uci."""

import os
import pathlib
import re
import subprocess
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
SBIN = HERE.parent / "files" / "usr" / "sbin"
sys.path.insert(0, str(HERE.parents[2] / "ham_tls"))
import ham_boundary  # noqa: E402
UCI = """#!/bin/sh
if [ "$1" = batch ]; then cat >> "$FAKE/batch"; exit 0; fi
if [ "$1" = commit ]; then echo "$*" >> "$FAKE/commits"; exit 0; fi
if [ "$2" = show ]; then cat "$FAKE/firewall_show" 2>/dev/null; exit 0; fi
if [ "$1" = add_list ]; then
    echo "$*" >> "$FAKE/addlist"; case $2 in hams_node_fw.main.*) ;; *) exit 0 ;; esac; kv=${2#hams_node_fw.main.}; k=${kv%%=*}; v=${kv#*=}
    if grep -q "^$k=" "$FAKE/uci"; then sed -i "s|^$k=\\(.*\\)|$k=\\1 $v|; s|^$k= |$k=|" "$FAKE/uci"; else echo "$k=$v" >> "$FAKE/uci"; fi
    exit 0
fi
key=${3#hams_node_fw.main.}
key=${key#hams_node.main.}
grep "^$key=" "$FAKE/uci" | head -n 1 | cut -d= -f2-
"""
BASE = {"enabled": "1", "iface": "wg-hams", "rf_iface": "rf0", "open": "tcp:8080 tcp:22"}


class Env:
    def __init__(self, test, **over):
        tmp = tempfile.TemporaryDirectory()
        test.addCleanup(tmp.cleanup)
        self.root = pathlib.Path(tmp.name)
        (self.root / "bin").mkdir()
        for name, text in (("uci", UCI), ("wg", '#!/bin/sh\necho "$*" >> "$FAKE/wgcalls"\n'), ("ip", "#!/bin/sh\nexit 0\n"), ("nft", '#!/bin/sh\necho "$*" >> "$FAKE/nftcalls"\n')):
            (self.root / "bin" / name).write_text(text)
            (self.root / "bin" / name).chmod(0o755)
        (self.root / "uci").write_text("".join("%s=%s\n" % kv for kv in dict(BASE, **over).items()))
        # hams-node-fw as found on PATH, the way it is installed next to hams-node-wg
        (self.root / "bin" / "hams-node-fw").symlink_to(SBIN / "hams-node-fw")
        self.env = dict(os.environ, PATH="%s:%s" % (self.root / "bin", os.environ["PATH"]), FAKE=str(self.root))

    def run(self, *args):
        return subprocess.run(["sh", *map(str, args)], env=self.env, capture_output=True, text=True)

    def read(self, name):
        p = self.root / name
        return p.read_text().splitlines() if p.exists() else []


class FwTests(unittest.TestCase):
    def test_zones_default_closed_and_open_port_gets_a_rule(self):
        env = Env(self)
        result = env.run(SBIN / "hams-node-fw", "render")
        self.assertEqual(result.returncode, 0, result.stderr)
        lines = result.stdout.splitlines()
        for z in ("hams_zone", "hams_rf_zone"):
            self.assertIn("set firewall.%s.input=DROP" % z, lines)
            self.assertIn("set firewall.%s.forward=DROP" % z, lines)
        self.assertIn("set firewall.hams_in_tcp_8080.dest_port=8080", lines)
        self.assertIn("set firewall.hams_in_tcp_8080.src=ham", lines)
        self.assertIn("set firewall.hams_in_tcp_8080.target=ACCEPT", lines)
        self.assertNotIn("set firewall.hams_zone.input=ACCEPT", lines)

    def test_rf_zone_accepts_ipsec_ah_for_the_authenticated_bgp_sessions(self):
        env = Env(self)
        lines = env.run(SBIN / "hams-node-fw", "render").stdout.splitlines()
        self.assertIn("set firewall.hams_rf_in_ah.proto=ah", lines)
        self.assertIn("set firewall.hams_rf_in_ah.src=hamrf", lines)
        self.assertIn("set firewall.hams_rf_in_ah.target=ACCEPT", lines)
        self.assertFalse(any(ln.startswith("set firewall.hams_in_ah") for ln in lines))

    def test_rf_zone_accepts_bgp_tcp_179_after_ah_or_the_rf_sessions_never_open(self):
        lines = Env(self).run(SBIN / "hams-node-fw", "render").stdout.splitlines()
        for want in ("set firewall.hams_rf_in_bgp.src=hamrf", "set firewall.hams_rf_in_bgp.proto=tcp", "set firewall.hams_rf_in_bgp.dest_port=179", "set firewall.hams_rf_in_bgp.target=ACCEPT"):
            self.assertIn(want, lines)
        self.assertFalse(any(ln.startswith("set firewall.hams_in_bgp") for ln in lines), "never toward the tunnel zone")

    def test_zones_match_both_netifd_and_device_names(self):
        # fw4 zone `network` takes netifd names, `device` takes device names; the lists hold either, so each name goes in both.
        env = Env(self)
        lines = env.run(SBIN / "hams-node-fw", "render").stdout.splitlines()
        for sec, name in (("hams_rf_zone", "rf0"), ("hams_zone", "wg-hams")):
            if "add_list firewall.%s.network=%s" % (sec, name) in lines:
                self.assertIn("add_list firewall.%s.device=%s" % (sec, name), lines)
        self.assertTrue([x for x in lines if x.startswith("add_list firewall.hams_rf_zone.device=")])

    def test_no_open_ports_means_no_rules(self):
        lines = Env(self, open="").run(SBIN / "hams-node-fw", "render").stdout.splitlines()
        self.assertEqual([ln for ln in lines if "=rule" in ln and "hams_in_" in ln], [])
        self.assertIn("set firewall.hams_zone.input=DROP", lines)

    def test_encrypted_service_port_never_opened_toward_rf(self):
        result = Env(self).run(SBIN / "hams-node-fw", "render")
        lines = result.stdout.splitlines()
        self.assertIn("set firewall.hams_in_tcp_22=rule", lines)  # the tunnel side may
        self.assertNotIn("set firewall.hams_rf_in_tcp_22=rule", lines)
        self.assertIn("set firewall.hams_rf_in_tcp_8080=rule", lines)
        self.assertIn("not opened toward RF", result.stderr)

    def test_disabled_and_bad_input(self):
        self.assertEqual(Env(self, enabled="0").run(SBIN / "hams-node-fw", "render").stdout, "")
        for over in ({"open": "tcp:80;x"}, {"iface": "a b;c"}, {"rf_iface": "wg-hams"}):
            result = Env(self, **over).run(SBIN / "hams-node-fw", "render")
            self.assertNotEqual(result.returncode, 0, over)

    def test_apply_commits(self):
        env = Env(self)
        self.assertEqual(env.run(SBIN / "hams-node-fw", "apply").returncode, 0)
        self.assertIn("set firewall.hams_zone.name=ham", env.read("batch"))
        self.assertEqual(env.read("commits"), ["commit firewall"])

    def test_is_rf(self):
        env = Env(self)
        self.assertEqual(env.run(SBIN / "hams-node-fw", "is-rf", "rf0").returncode, 0)
        self.assertEqual(env.run(SBIN / "hams-node-fw", "is-rf", "wg-hams").returncode, 1)


FIREWALL_SHOW = """firewall.lan=zone
firewall.lan.name=lan
firewall.hams_zone=zone
firewall.hams_zone.name=ham
firewall.hams_rf_zone=zone
firewall.hams_rf_zone.name=hamrf
firewall.hams_in_tcp_8080=rule
firewall.hams_in_tcp_8080.name=hams-open-tcp-8080
firewall.hams_rf_in_udp_5000=rule
firewall.my_hams_in_x=rule
firewall.hams_mine=zone
"""


class RemoveTests(unittest.TestCase):
    def test_remove_deletes_only_the_sections_it_created(self):
        env = Env(self)
        (env.root / "firewall_show").write_text(FIREWALL_SHOW)
        self.assertEqual(env.run(SBIN / "hams-node-fw", "remove").returncode, 0)
        batch = env.read("batch")
        self.assertEqual(sorted(batch), sorted([
            "delete firewall.hams_zone", "delete firewall.hams_rf_zone",
            "delete firewall.hams_in_tcp_8080", "delete firewall.hams_rf_in_udp_5000"]))
        self.assertEqual(env.read("commits"), ["commit firewall"])

    def test_remove_is_idempotent_when_nothing_is_left(self):
        env = Env(self)
        (env.root / "firewall_show").write_text("firewall.lan=zone\n")
        self.assertEqual(env.run(SBIN / "hams-node-fw", "remove").returncode, 0)
        self.assertEqual(env.run(SBIN / "hams-node-fw", "remove").returncode, 0)
        self.assertEqual(env.read("batch"), [])
        self.assertEqual(env.read("commits"), [])

    def test_remove_works_when_the_fw_config_is_disabled(self):
        env = Env(self, enabled="0")
        (env.root / "firewall_show").write_text(FIREWALL_SHOW)
        self.assertEqual(env.run(SBIN / "hams-node-fw", "remove").returncode, 0)
        self.assertIn("delete firewall.hams_zone", env.read("batch"))

    def test_apply_while_disabled_removes_stale_zones(self):
        env = Env(self, enabled="0")
        (env.root / "firewall_show").write_text(FIREWALL_SHOW)
        self.assertEqual(env.run(SBIN / "hams-node-fw", "apply").returncode, 0)
        self.assertIn("delete firewall.hams_zone", env.read("batch"))
        self.assertEqual(env.read("commits"), ["commit firewall"])

    def test_enabled_when_enrolled_unless_switched_off(self):
        def run(env):
            return env.run(SBIN / "hams-node-fw", "render").stdout

        self.assertIn("set firewall.hams_zone.name=ham", run(Env(self, enabled="", prefix60="2001:db8:ab40:10::/60")))
        self.assertEqual(run(Env(self, enabled="", prefix60="")), "")
        self.assertEqual(run(Env(self, enabled="0", prefix60="2001:db8:ab40:10::/60")), "")

    def test_lan_reaches_ham_but_ham_never_reaches_lan(self):
        lines = Env(self).run(SBIN / "hams-node-fw", "render").stdout.splitlines()
        self.assertIn("set firewall.hams_fwd_lan_ham=forwarding", lines)
        self.assertIn("set firewall.hams_fwd_lan_ham.src=lan", lines)
        self.assertIn("set firewall.hams_fwd_lan_ham.dest=ham", lines)
        self.assertEqual([ln for ln in lines if ln.endswith("=forwarding")], ["set firewall.hams_fwd_lan_ham=forwarding"])
        for z in ("ham", "hamrf"):
            sec = "hams_drop_%s_lan" % z
            self.assertIn("set firewall.%s=rule" % sec, lines)
            self.assertIn("set firewall.%s.src=%s" % (sec, z), lines)
            self.assertIn("set firewall.%s.dest=lan" % sec, lines)
            self.assertIn("set firewall.%s.target=DROP" % sec, lines)
        # "list open" only ever opens the router's own input (no dest on an open rule)
        self.assertEqual([ln for ln in lines if ln.startswith("set firewall.hams_in_") and ".dest=" in ln and "dest_port" not in ln], [])

    def test_ensure_iface_puts_ham_and_rf_interfaces_in_zones(self):
        env = Env(self, iface="", rf_iface="")
        self.assertEqual(env.run(SBIN / "hams-node-fw", "ensure", "wg-hams").returncode, 0)
        self.assertEqual(env.run(SBIN / "hams-node-fw", "ensure", "-r", "rf0").returncode, 0)
        self.assertIn("add_list hams_node_fw.main.iface=wg-hams", env.read("addlist"))
        self.assertIn("add_list hams_node_fw.main.rf_iface=rf0", env.read("addlist"))
        self.assertIn("set firewall.hams_zone.name=ham", env.read("batch"))

    def test_a_new_radio_joins_the_boundary_set_of_rf_interfaces_and_a_tunnel_does_not(self):
        env = Env(self)
        self.assertEqual(env.run(SBIN / "hams-node-fw", "ensure", "-r", "wlan0-mesh").returncode, 0)
        self.assertEqual(env.run(SBIN / "hams-node-fw", "ensure", "wg-hams").returncode, 0)
        self.assertEqual(
            env.read("nftcalls"),
            ['add element inet hams_boundary rf_ifaces { "wlan0-mesh" }', 'add element inet hams_inspect rf_ifaces { "wlan0-mesh" }'],
        )

    def test_a_radio_the_member_listed_joins_the_live_boundary_set_too(self):
        # rf0 is already in hams_node_fw.main.rf_iface (the member's one setting); `hams-node-rf scan` runs ensure -r on it at boot and on
        # every ifup, and that must still put it in the running nft set (the table may have been loaded before the member added it)
        env = Env(self)
        self.assertEqual(env.run(SBIN / "hams-node-fw", "ensure", "-r", "rf0").returncode, 0)
        self.assertEqual(env.read("addlist"), [])
        self.assertEqual(
            env.read("nftcalls"),
            ['add element inet hams_boundary rf_ifaces { "rf0" }', 'add element inet hams_inspect rf_ifaces { "rf0" }'],
        )

    def test_the_encrypted_port_list_is_the_boundarys_list(self):
        # QUIC and DoQ (udp 443, 853) are encrypted too: the boundary drops them toward RF, so this firewall must never open them toward RF either
        text = (SBIN / "hams-node-fw").read_text()
        listed = set(re.search(r'^ENCRYPTED_PORTS="([^"]*)"', text, re.M).group(1).split())
        boundary = {"tcp:%d" % p for p in ham_boundary.ENCRYPTED_TCP} | {"udp:%d" % p for p in ham_boundary.ENCRYPTED_UDP}
        self.assertEqual(listed, boundary)

    def test_a_quic_port_is_not_opened_toward_rf(self):
        result = Env(self, open="udp:443 tcp:8080").run(SBIN / "hams-node-fw", "render")
        lines = result.stdout.splitlines()
        self.assertIn("set firewall.hams_in_udp_443.src=ham", lines)
        self.assertNotIn("set firewall.hams_rf_in_udp_443=rule", lines)
        self.assertIn("set firewall.hams_rf_in_tcp_8080=rule", lines)

    def test_apply_adds_the_nodes_prefix_to_the_boundary_source_set(self):
        env = Env(self, prefix60="2001:db8:ab40:10::/60")
        self.assertEqual(env.run(SBIN / "hams-node-fw", "apply").returncode, 0)
        self.assertIn("add element inet hams_boundary ham_src { 2001:db8:ab40:10::/60 }", env.read("nftcalls"))

    def test_no_forwarding_from_the_lan_or_the_tunnel_to_rf_is_rendered(self):
        # LAN hosts reach RF only if the member adds a forwarding; the boundary then applies to it whatever the source (ham_boundary forward chain)
        lines = Env(self).run(SBIN / "hams-node-fw", "render").stdout.splitlines()
        self.assertEqual([ln for ln in lines if ln.endswith(".dest=hamrf")], [])

    def test_ensure_refuses_wireguard_name_on_rf_and_is_idempotent(self):
        env = Env(self)
        self.assertNotEqual(env.run(SBIN / "hams-node-fw", "ensure", "rf0").returncode, 0)
        self.assertEqual(env.run(SBIN / "hams-node-fw", "ensure", "wg-hams").returncode, 0)
        self.assertEqual(env.read("addlist"), [])

    def test_check_fails_for_a_wireguard_interface_in_no_zone(self):
        env = Env(self)
        (env.root / "bin" / "wg").write_text('#!/bin/sh\necho "wg-hams wg-ondemand"\n')
        result = env.run(SBIN / "hams-node-fw", "check")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("wg-ondemand", result.stderr)
        self.assertNotIn("wg-hams", result.stderr)


class HamlanTests(unittest.TestCase):
    def render(self, **over):
        return Env(self, **over).run(SBIN / "hams-node-fw", "render")

    def test_nothing_exists_unless_designated(self):
        out = self.render().stdout
        self.assertNotIn("hams_hl_", out.replace("delete firewall.hams_hl_", ""))
        self.assertNotIn("network.hamlan", out)

    def test_vlan_segment_zone_forwardings_and_isolation(self):
        lines = self.render(hamlan_vlan="42").stdout.splitlines()
        for want in ("set network.hamlan_dev.type=8021q", "set network.hamlan_dev.vid=42", "set network.hamlan_dev.name=br-lan.42",
                     "set network.hamlan.device=br-lan.42", "set firewall.hams_hl_zone.name=hamlan", "set firewall.hams_hl_zone.input=DROP",
                     "set firewall.hams_hl_zone.forward=DROP", "set firewall.hams_hl_drop_lan.src=hamlan", "set firewall.hams_hl_drop_lan.dest=lan",
                     "set firewall.hams_hl_drop_lan.target=DROP"):
            self.assertIn(want, lines)
        fwd = {}
        for ln in lines:
            if ln.startswith("set firewall.hams_hl_fwd_") and (".src=" in ln or ".dest=" in ln):
                sec, kv = ln[len("set firewall."):].split(".", 1)
                fwd.setdefault(sec, {})[kv.split("=")[0]] = kv.split("=")[1]
        edges = sorted((v["src"], v["dest"]) for v in fwd.values())
        self.assertEqual(edges, [("ham", "hamlan"), ("hamlan", "ham"), ("hamrf", "hamlan"), ("lan", "hamlan")])
        self.assertNotIn(("hamlan", "lan"), edges)
        # the toward-RF side never carries an encrypted-service port
        self.assertIn("set firewall.hams_hl_rfdrop_tcp_22.dest_port=22", lines)
        self.assertIn("set firewall.hams_hl_rfdrop_tcp_22.src=hamrf", lines)

    def test_port_segment_is_its_own_bridge(self):
        lines = self.render(hamlan_port="lan4").stdout.splitlines()
        self.assertIn("set network.hamlan_dev.type=bridge", lines)
        self.assertIn("set network.hamlan_dev.name=br-hamlan", lines)
        self.assertIn("add_list network.hamlan_dev.ports=lan4", lines)
        self.assertIn("set network.hamlan.device=br-hamlan", lines)

    def test_hamlan_open_restricts_inbound_to_listed_hosts(self):
        lines = self.render(hamlan_vlan="42", hamlan_open="2001:db8:ab40:11::10/443 2001:db8:ab40:11::11/udp:5000").stdout.splitlines()
        self.assertNotIn("set firewall.hams_hl_fwd_ham_in=forwarding", lines)
        self.assertNotIn("set firewall.hams_hl_fwd_hamrf_in=forwarding", lines)
        self.assertIn("set firewall.hams_hl_in_ham_1.dest_ip=2001:db8:ab40:11::10", lines)
        self.assertIn("set firewall.hams_hl_in_ham_1.dest_port=443", lines)
        self.assertIn("set firewall.hams_hl_in_ham_2.proto=udp", lines)
        self.assertNotIn("set firewall.hams_hl_in_hamrf_1=rule", lines)  # 443 is encrypted: never toward RF
        self.assertIn("set firewall.hams_hl_in_hamrf_2=rule", lines)

    def test_bad_designations_refused(self):
        for over in ({"hamlan_vlan": "0"}, {"hamlan_vlan": "5000"}, {"hamlan_vlan": "4x"}, {"hamlan_vlan": "42", "hamlan_port": "lan4"},
                     {"hamlan_port": "a;b"}, {"hamlan_vlan": "42", "hamlan_open": "nonsense"}):
            self.assertNotEqual(self.render(**over).returncode, 0, over)

    def test_apply_gives_the_segment_a_slash64_through_hams_node_lan(self):
        env = Env(self, hamlan_vlan="42")
        (env.root / "bin" / "hams-node-lan").write_text('#!/bin/sh\necho "$*" >> "$FAKE/lancalls"\n')
        (env.root / "bin" / "hams-node-lan").chmod(0o755)
        self.assertEqual(env.run(SBIN / "hams-node-fw", "apply").returncode, 0)
        self.assertIn("add_list hams_node_lan.main.interface=lan", env.read("addlist"))
        self.assertIn("add_list hams_node_lan.main.interface=hamlan", env.read("addlist"))
        self.assertEqual(env.read("lancalls"), ["apply"])
        self.assertIn("commit network", env.read("commits"))


class WireguardZoneOnApply(unittest.TestCase):
    def test_wg_apply_puts_its_interface_in_the_ham_zone(self):
        env = Env(self, iface="")
        (env.root / "peers").write_text("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA= 192.0.2.7:51820 2001:db8:ab01::/48\n")
        self.assertEqual(env.run(SBIN / "hams-node-wg", "apply", "wg-hams", "internet", env.root / "peers").returncode, 0)
        self.assertIn("add_list hams_node_fw.main.iface=wg-hams", env.read("addlist"))

    def test_rf_route_apply_on_rf_puts_the_interface_in_hamrf(self):
        env = Env(self, rf_iface="")
        (env.root / "pfx").write_text("2001:db8:ab01::/48\n")
        self.assertEqual(env.run(SBIN / "hams-node-rf-route", "apply", "rf0", "rf", env.root / "pfx").returncode, 0)
        self.assertIn("add_list hams_node_fw.main.rf_iface=rf0", env.read("addlist"))


class WireguardRefusedOnRfInterface(unittest.TestCase):
    def test_wg_refused_on_an_interface_set_to_rf_even_if_called_as_internet(self):
        env = Env(self)
        peers = env.root / "peers"
        peers.write_text("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA= 192.0.2.7:51820 2001:db8:ab01::/48\n")
        result = env.run(SBIN / "hams-node-wg", "apply", "rf0", "internet", peers)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("rf", result.stderr)
        self.assertEqual(env.read("wgcalls"), [])

    def test_wg_still_works_on_a_tunnel_interface(self):
        env = Env(self)
        peers = env.root / "peers"
        peers.write_text("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA= 192.0.2.7:51820 2001:db8:ab01::/48\n")
        self.assertEqual(env.run(SBIN / "hams-node-wg", "apply", "wg-hams", "internet", peers).returncode, 0)
        self.assertEqual(len(env.read("wgcalls")), 1)


if __name__ == "__main__":
    unittest.main()
