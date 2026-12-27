# SPDX-License-Identifier: AGPL-3.0-or-later
"""aredn_firewall against the stock AREDN 4.26.10.0 firewall file (copied from the release image's /etc/config.mesh/firewall)."""

import importlib.util
import pathlib
import unittest

HERE = pathlib.Path(__file__).resolve().parent
_spec = importlib.util.spec_from_file_location("aredn_firewall", pathlib.Path(__file__).resolve().parent.parent / "tools" / "aredn_firewall.py")
af = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(af)

STOCK = (HERE / "data" / "aredn_4.26.10.0_config.mesh_firewall").read_text()


class Stock(unittest.TestCase):
    def setUp(self):
        self.fw = af.Firewall(STOCK)

    def test_zones_and_forwardings_parsed(self):
        self.assertEqual(set(self.fw.zones), {"lan", "wan", "wifi", "dtdlink", "vpn"})
        self.assertIn(("lan", "wifi"), self.fw.forwardings)
        self.assertIn(("wifi", "wifi"), self.fw.forwardings)
        self.assertNotIn(("wifi", "lan"), self.fw.forwardings)
        self.assertEqual(self.fw.zones["wifi"]["network"], ["mesh", "fast", "wifi", "wifi0", "wifi1"])

    def test_stock_accepts_only_the_node_services_at_the_node(self):
        for proto, port in (("tcp", 80), ("tcp", 2222), ("tcp", 9623), ("udp", 6696), ("udp", 161)):
            self.assertTrue(self.fw.accepts_at_node("wifi", proto, port), (proto, port))
        for proto, port in (("udp", 8444), ("tcp", 8444), ("udp", 2222), ("tcp", 6696)):
            self.assertFalse(self.fw.accepts_at_node("wifi", proto, port), (proto, port))

    def test_stock_forwards_nothing_from_the_mesh_to_lan(self):
        self.assertFalse(self.fw.forwards_to_lan("wifi", "udp", 8444))
        self.assertFalse(self.fw.forwards_to_lan("dtdlink", "tcp", 8444))

    def test_commands_for_a_relay_on_the_node(self):
        cmds = af.needed(self.fw, [("udp", 8444), ("tcp", 8444), ("tcp", 80)])
        self.assertEqual(sum(c == "uci add firewall rule" for c in cmds), 2)  # port 80 is already accepted
        self.assertIn("uci set firewall.@rule[-1].dest_port='8444'", cmds)
        self.assertTrue(cmds[-1].startswith("uci commit firewall"))

    def test_commands_for_a_relay_behind_the_node(self):
        cmds = af.needed(self.fw, [("udp", 8444), ("tcp", 8444)], behind="172.27.0.10", zones=("wifi", "dtdlink"))
        self.assertEqual(cmds, [
            "uci -c /etc/config.mesh set setup.ports=ports",
            "uci -c /etc/config.mesh add_list setup.ports.port='wifi:udp:8444:172.27.0.10:8444:1'",
            "uci -c /etc/config.mesh add_list setup.ports.port='wifi:tcp:8444:172.27.0.10:8444:1'",
            "uci -c /etc/config.mesh commit setup", "/usr/local/bin/node-setup", "reboot"])


class Synthetic(unittest.TestCase):
    TEXT = """
config zone
	option name 'wifi'
	option input 'REJECT'
config zone
	option name 'open'
	option input 'ACCEPT'
config forwarding
	option src 'wifi'
	option dest 'lan'
config rule
	option src 'wifi'
	option proto 'udp'
	option dest_port '8000-8500'
	option target 'ACCEPT'
config redirect
	option src 'open'
	option proto 'tcp'
	option src_dport '8444'
	option dest_ip '10.0.0.2'
	option target 'DNAT'
"""

    def test_ranges_zone_accept_forwarding_and_redirect(self):
        fw = af.Firewall(self.TEXT)
        self.assertTrue(fw.accepts_at_node("wifi", "udp", 8444))
        self.assertFalse(fw.accepts_at_node("wifi", "tcp", 8444))
        self.assertTrue(fw.accepts_at_node("open", "tcp", 1))
        self.assertTrue(fw.forwards_to_lan("wifi", "tcp", 1))
        self.assertTrue(fw.forwards_to_lan("open", "tcp", 8444))
        self.assertFalse(fw.forwards_to_lan("open", "udp", 8444))
        self.assertEqual(af.needed(fw, [("udp", 8444)], zones=("wifi",)), [])

    def test_unknown_zone_accepts_nothing(self):
        self.assertFalse(af.Firewall(self.TEXT).accepts_at_node("nope", "udp", 1))


if __name__ == "__main__":
    unittest.main()
