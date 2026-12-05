# SPDX-License-Identifier: AGPL-3.0-or-later
"""Tests for the generated Part 97 boundary ruleset: encrypted flows toward the mesh are refused and counted,
integrity-only TLS and plain flows pass and are station-ID logged."""

import json
import os
import re
import unittest

import ham_boundary


def chain(text, name):
    return re.search(r"chain %s \{(.*?)\n\t\}" % name, text, re.S).group(1)


def to_mesh(text):
    return [line.strip() for line in chain(text, "forward").splitlines() if line.strip().startswith('oifname @rf_ifaces')]


def first_match(text, proto, port):
    """The first forward rule toward the mesh that matches proto/port, as a (verdict, line) pair."""
    for line in to_mesh(text):
        if line.startswith('oifname @rf_ifaces ') and not re.search(r"(tcp|udp) dport", line):
            continue
        m = re.search(r"%s dport \{ ([\d, ]+) \}" % proto, line)
        if m and str(port) in [p.strip() for p in m.group(1).split(",")]:
            return line.split()[-1], line
    return None, None


class BoundaryTests(unittest.TestCase):
    def setUp(self):
        self.text = ham_boundary.render_ruleset({"wg_port": 51821})

    def test_wireguard_toward_the_mesh_is_dropped_and_counted(self):
        # Tests [@ANCHOR: ham_boundary:render_ruleset]
        for port in (51821, 51820, 5525):
            verdict, line = first_match(self.text, "udp", port)
            self.assertEqual(verdict, "drop", port)
            self.assertIn("refused_encrypted", line)

    def test_encrypting_tls_and_other_encrypted_ports_are_dropped_and_counted(self):
        for port in (443, 853, 22, 993):
            verdict, line = first_match(self.text, "tcp", port)
            self.assertEqual(verdict, "drop", port)
            self.assertIn("refused_encrypted", line)

    def test_esp_is_dropped(self):
        self.assertTrue(any("esp" in r and "drop" in r for r in to_mesh(self.text)))

    def test_integrity_only_tls_port_and_plain_http_pass_with_station_id_log(self):
        for port in (8443, 80):
            verdict, line = first_match(self.text, "tcp", port)
            self.assertEqual(verdict, "accept", port)
            self.assertIn("log group 97 prefix", line)
            self.assertIn("ct state new", line)

    def test_hams_ssh_and_reliable_broadcast_pass_toward_rf_and_port_22_does_not(self):
        verdict, line = first_match(self.text, "tcp", 2022)
        self.assertEqual(verdict, "accept")
        self.assertIn("ct state new", line)
        self.assertEqual(first_match(self.text, "tcp", 22)[0], "drop")
        verdict, line = first_match(self.text, "udp", 8444)
        self.assertEqual(verdict, "accept")
        self.assertIn("ct state new", line)

    def test_the_ssh_port_cannot_be_an_encrypted_one(self):
        self.assertFalse({2022, 8444} & (set(ham_boundary.ENCRYPTED_TCP) | set(ham_boundary.ENCRYPTED_UDP)))

    def test_everything_else_toward_the_mesh_is_dropped_by_default(self):
        self.assertTrue(to_mesh(self.text)[-1].endswith("counter name refused_other drop"))

    def test_encrypted_rules_come_before_any_accept_for_a_port(self):
        rules = to_mesh(self.text)
        first_accept = min(i for i, r in enumerate(rules) if r.endswith("accept"))
        self.assertTrue(all("refused_encrypted" in r for r in rules[:first_accept]))
        self.assertGreaterEqual(first_accept, 3)

    def test_the_wireguard_overlay_port_is_refused_from_the_mesh_side(self):
        self.assertIn('iifname @rf_ifaces udp dport 51821 drop', chain(self.text, "input"))

    def test_counters_are_declared(self):
        for name in ("refused_encrypted", "refused_other", "forwarded_to_mesh"):
            self.assertIn("counter %s { }" % name, self.text)

    def test_allowing_an_encrypted_port_toward_the_mesh_is_refused(self):
        with self.assertRaises(ValueError):
            ham_boundary.render_ruleset({"plain_tcp_ports": [443]})
        with self.assertRaises(ValueError):
            ham_boundary.render_ruleset({"ham_tls_port": 22})
        with self.assertRaises(ValueError):
            ham_boundary.render_ruleset({"plain_udp_ports": [51820]})

    def test_encrypted_traffic_is_marked_for_the_tunnel_only_table_and_mesh_traffic_is_not(self):
        steer = chain(self.text, "steer")
        self.assertIn('iifname @rf_ifaces return', steer)
        self.assertIn("meta l4proto { esp } meta mark set 151", steer)
        self.assertRegex(steer, r"udp dport \{[^}]*51820[^}]*\} meta mark set 151")
        self.assertRegex(steer, r"tcp dport \{[^}]*443[^}]*\} meta mark set 151")
        self.assertNotRegex(steer, r"dport \{[^}]*\b(80|2022|8443|53|8444)\b[^}]*\} meta mark")
        self.assertLess(steer.index("return"), steer.index("meta mark set"))
        self.assertIn("meta mark set 7", ham_boundary.render_ruleset({"tunnel_mark": 7}))

    def test_the_nodes_own_encrypted_traffic_is_marked_in_the_output_hook(self):
        out = chain(self.text, "steer_out")
        self.assertIn("type route hook output", out)
        self.assertIn("meta l4proto { esp } meta mark set 151", out)
        self.assertRegex(out, r"udp dport \{[^}]*51820[^}]*\} meta mark set 151")
        self.assertRegex(out, r"tcp dport \{[^}]*443[^}]*\} meta mark set 151")
        self.assertNotRegex(out, r"dport \{[^}]*\b(80|2022|8443|53|8444)\b[^}]*\} meta mark")

    def test_backstop_drops_encrypted_ports_leaving_on_the_rf_interface(self):
        out = chain(self.text, "output")
        self.assertIn("type filter hook output", out)
        self.assertRegex(out, r'oifname @rf_ifaces udp dport \{[^}]*51820[^}]*\} counter name refused_encrypted drop')
        self.assertRegex(out, r'oifname @rf_ifaces tcp dport \{[^}]*443[^}]*\} counter name refused_encrypted drop')
        self.assertIn('oifname @rf_ifaces meta l4proto { esp } counter name refused_encrypted drop', out)
        self.assertNotRegex(out, r"dport \{[^}]*\b(80|2022|8443|53|8444)\b[^}]*\} counter")

    def test_replies_from_encrypted_ports_never_leave_on_rf_in_output_and_forward(self):
        # Tests [@ANCHOR: ham_boundary:render_ruleset]  (E03: a node listener on 22/443 answers with that as the SOURCE port)
        for name in ("output", "forward"):
            out = chain(self.text, name)
            self.assertRegex(out, r'oifname @rf_ifaces tcp sport \{[^}]*\b22\b[^}]*\b443\b[^}]*\} counter name refused_encrypted drop', name)
            self.assertRegex(out, r'oifname @rf_ifaces udp sport \{[^}]*\b443\b[^}]*\b51821\b[^}]*\} counter name refused_encrypted drop', name)
            self.assertNotRegex(out, r"sport \{[^}]*\b(80|2022|8443|53|8444)\b[^}]*\}", name)
            # before any accept that could pass a reply (established, our /60 sources)
            self.assertLess(out.index("tcp sport"), out.index("ct state new" if name == "forward" else "goto ham_output"), name)

    def test_a_forwarded_reply_with_an_encrypted_source_port_is_refused_toward_rf(self):
        # Tests [@ANCHOR: ham_boundary:render_ruleset]
        for proto, sport in (("tcp", 22), ("tcp", 443), ("udp", 443)):
            self.assertEqual(evaluate(self.text, {"to_rf": True, "proto": proto, "sport": sport, "dport": 40000, "new": False}), "refused_encrypted", (proto, sport))
        self.assertEqual(evaluate(self.text, {"to_rf": True, "proto": "tcp", "sport": 22, "dport": 40000, "new": False}), "refused_encrypted")
        self.assertEqual(evaluate(self.text, {"to_rf": False, "proto": "tcp", "sport": 22, "dport": 40000, "new": False}), "forward")
        self.assertEqual(evaluate(self.text, {"to_rf": True, "proto": "tcp", "sport": 80, "dport": 40000, "new": False}), "forward")

    def test_rf_side_requests_to_encrypted_ports_are_dropped_in_input_with_no_admin_exemption(self):
        # Tests [@ANCHOR: ham_boundary:render_ruleset]  (Bruce 2026-12-04: no encryption on the hams.com network; nodes are administered off it)
        out = chain(self.text, "input")
        self.assertRegex(out, r'iifname @rf_ifaces tcp dport \{[^}]*\b22\b[^}]*\b443\b[^}]*\} counter name refused_encrypted drop')
        self.assertRegex(out, r'iifname @rf_ifaces udp dport \{[^}]*\b443\b[^}]*\b51821\b[^}]*\} counter name refused_encrypted drop')
        self.assertNotIn("accept", out.replace("policy accept", ""))
        for line in out.splitlines():
            self.assertNotRegex(line, r"saddr|ct state|iifname !=", line)

    def test_replies_and_requests_on_encrypted_ports_pass_on_non_rf_interfaces(self):
        for name in ("input", "output", "forward"):
            for line in chain(self.text, name).splitlines():
                if "sport" in line or ("iifname" in line and "dport" in line):
                    self.assertRegex(line, r"(oifname|iifname) @rf_ifaces", line)
        self.assertIn("oifname != @rf_ifaces accept", chain(self.text, "output"))

    def test_other_interfaces_are_not_filtered(self):
        self.assertIn('oifname != @rf_ifaces accept', chain(self.text, "forward"))

    def test_rf_interfaces_come_from_config_as_a_set_the_rules_share(self):
        # Tests [@ANCHOR: ham_boundary:render_ruleset]
        self.assertIn('elements = { "br-dtdlink" }', self.text)
        text = ham_boundary.render_ruleset({"mesh_if": ["wlan0-mesh", "br-dtdlink", "wlan1-mesh"]})
        self.assertIn('elements = { "br-dtdlink", "wlan0-mesh", "wlan1-mesh" }', text)
        self.assertEqual(ham_boundary.render_ruleset({"mesh_if": "wlan0-mesh"}).count("wlan0-mesh"), 1)
        self.assertIn("set rf_ifaces {", ham_boundary.render_ruleset({"mesh_if": []}))  # radios are added at run time (hams-node-fw ensure -r)

    def test_quic_and_other_encrypted_udp_are_dropped_by_name_and_steered_to_the_tunnel(self):
        for port in (443, 853):
            verdict, line = first_match(self.text, "udp", port)
            self.assertEqual(verdict, "drop", port)
            self.assertIn("refused_encrypted", line)
            self.assertRegex(chain(self.text, "steer"), r"udp dport \{[^}]*\b%d\b[^}]*\} meta mark set 151" % port)

    def test_a_lan_host_forwarded_toward_rf_meets_the_same_allow_list(self):
        # Tests [@ANCHOR: ham_boundary:render_ruleset]
        # Bruce 2026-12-04 (explain gap E10): AREDN mesh transit (RF in, RF out, not ours) is exempt; traffic from our side is still held to the list.
        for src in ("lan", "tunnel", "ours"):
            for flow, verdict in (({"proto": "tcp", "dport": 80, "new": True}, "forward"), ({"proto": "tcp", "dport": 443, "new": True}, "refused_encrypted"),
                                  ({"proto": "udp", "dport": 4433, "new": True}, "refused_other"), ({"proto": "tcp", "dport": 5222, "new": True}, "refused_other")):
                self.assertEqual(evaluate(self.text, dict(flow, to_rf=True, src=src)), verdict, (src, flow))
        self.assertEqual(evaluate(self.text, {"to_rf": False, "proto": "udp", "dport": 4433, "new": True}), "forward")

    def test_mesh_transit_rf_to_rf_passes_untouched(self):
        # Tests [@ANCHOR: ham_boundary:render_ruleset]
        # Bruce 2026-12-04, explain gap E10: "Exempt mesh transit."
        for flow in ({"proto": "tcp", "dport": 443}, {"proto": "tcp", "dport": 22}, {"proto": "udp", "dport": 51820}, {"proto": "esp"}, {"proto": "tcp", "dport": 5222}):
            self.assertEqual(evaluate(self.text, dict(flow, to_rf=True, src="rf", new=True)), "forward", flow)
            self.assertEqual(evaluate(self.text, dict(flow, to_rf=True, src="rf", new=True, v4=True)), "forward", flow)
        # a packet from RF addressed to or from the node's /60 is not transit
        self.assertEqual(evaluate(self.text, {"proto": "tcp", "dport": 443, "to_rf": True, "src": "rf", "new": True, "ours": True}), "refused_encrypted")

    def test_mesh_transit_rf_to_rf_on_port_22_passes_as_source_or_destination_port(self):
        # Tests [@ANCHOR: ham_boundary:render_ruleset]  (the E03 sport rules must not drop RF-to-RF transit)
        for flow in ({"proto": "tcp", "dport": 22}, {"proto": "tcp", "sport": 22, "dport": 40000}):
            for v4 in (False, True):
                self.assertEqual(evaluate(self.text, dict(flow, to_rf=True, src="rf", new=False, v4=v4)), "forward", (flow, v4))
        self.assertEqual(evaluate(self.text, {"proto": "tcp", "sport": 22, "dport": 40000, "to_rf": True, "src": "lan", "new": False}), "refused_encrypted")

    def test_lan_to_rf_https_is_dropped_and_port_80_is_allowed_and_logged(self):
        # Tests [@ANCHOR: ham_boundary:render_ruleset]
        self.assertEqual(evaluate(self.text, {"proto": "tcp", "dport": 443, "to_rf": True, "src": "lan", "new": True}), "refused_encrypted")
        verdict, line = first_match(self.text, "tcp", 80)
        self.assertEqual(verdict, "accept")
        self.assertIn("log group 97 prefix", line)

    def test_tunnel_to_rf_is_still_filtered(self):
        # Tests [@ANCHOR: ham_boundary:render_ruleset]
        self.assertEqual(evaluate(self.text, {"proto": "tcp", "dport": 22, "to_rf": True, "src": "tunnel", "new": True}), "refused_encrypted")
        self.assertEqual(evaluate(self.text, {"proto": "tcp", "dport": 5222, "to_rf": True, "src": "tunnel", "new": True}), "refused_other")

    def test_the_nodes_output_toward_rf_is_default_deny_only_for_our_network_addresses(self):
        # Tests [@ANCHOR: ham_boundary:render_ruleset]
        out = chain(self.text, "output")
        self.assertIn("oifname != @rf_ifaces accept", out)
        self.assertIn("oifname @rf_ifaces ip6 saddr @ham_src goto ham_output", out)
        ham = [ln.strip() for ln in chain(self.text, "ham_output").splitlines() if ln.strip() and not ln.strip().startswith("#")]
        self.assertTrue(ham[-1].endswith("counter name refused_other drop"))
        for allowed in ("tcp dport { 80, 2022, 8443 } accept", "udp dport { 53, 8444 } accept", "ct state established,related accept", "tcp dport 179 accept", "meta l4proto { ah, icmp, icmpv6 } accept"):
            self.assertIn(allowed, ham)
        self.assertNotRegex("\n".join(ham), r"udp dport \{[^}]*\b443\b[^}]*\} accept")  # QUIC from our network is refused

    def test_aredn_own_traffic_is_not_held_to_the_allow_list_but_encrypted_ports_still_are(self):
        # Tests [@ANCHOR: ham_boundary:render_ruleset]
        out = chain(self.text, "output")
        # OLSR 698, Babel 6696, DHCP 67/68, NTP 123 and other AREDN plaintext: never named, never dropped; the chain policy accepts them
        self.assertNotRegex(out, r"\b(698|6696|67|68|123)\b")
        self.assertIn("policy accept", out)
        lines = [ln.strip() for ln in out.splitlines() if ln.strip().startswith("oifname")]
        self.assertEqual(len(lines), 7)
        self.assertEqual(lines[-1], "oifname @rf_ifaces ip6 saddr @ham_src goto ham_output")  # the only other restriction is scoped to our addresses
        self.assertTrue(all("refused_encrypted" in ln for ln in lines[1:-1]))  # encrypted ports are dropped for everyone

    def test_our_prefixes_are_rendered_into_the_source_set(self):
        text = ham_boundary.render_ruleset({"ham_prefixes": ["2001:db8:ab50::/60", "2001:db8:ab40::/60"]})
        self.assertIn("elements = { 2001:db8:ab40::/60, 2001:db8:ab50::/60 }", text)
        self.assertIn("flags interval;", self.text)

    def test_syslog_backend_has_no_nflog_group(self):
        text = ham_boundary.render_ruleset({"log_backend": "syslog"})
        self.assertNotIn("log group", text)
        self.assertIn('ct state new log prefix "hams-station-id " counter', text)
        with self.assertRaises(ValueError):
            ham_boundary.render_ruleset({"log_backend": "none"})


if __name__ == "__main__":
    unittest.main()


def evaluate(text, flow):
    """Run one flow through the rendered forward chain, in order; return forward, refused_encrypted or refused_other."""
    if not flow["to_rf"]:
        return "forward"
    for line in chain(text, "forward").splitlines():
        line = line.strip()
        if line.startswith('iifname @rf_ifaces oifname @rf_ifaces '):  # mesh transit exemption (explain gap E10)
            if flow.get("src") == "rf" and (flow.get("v4") or not flow.get("ours")) and ("nfproto ipv4" in line) == bool(flow.get("v4")):
                return "forward"
            continue
        if not line.startswith('oifname @rf_ifaces '):
            continue
        rest = line.split(None, 2)[2]
        proto, port, new = flow["proto"], flow.get("dport"), flow["new"]
        if rest.startswith("meta l4proto"):
            hit = proto == "esp"
        elif re.match(r"(tcp|udp) [ds]port", rest):
            m = re.match(r"(tcp|udp) ([ds])port \{ ([\d, ]+) \}", rest)
            hit = proto == m.group(1) and (port if m.group(2) == "d" else flow.get("sport")) in [int(p) for p in m.group(3).split(",")]
            hit = hit and ("ct state new" not in rest or new)
        elif rest.startswith("ct state established"):
            hit = not new
        elif rest.startswith("icmp type"):
            hit = proto == "icmp"
        elif rest.startswith("icmpv6 type"):
            hit = proto == "icmpv6"
        else:
            hit = True
        if hit:
            if rest.endswith("drop"):
                return "refused_encrypted" if "refused_encrypted" in rest else "refused_other"
            return "forward"
    raise AssertionError("no rule matched")


class ParityWithRustCoreTests(unittest.TestCase):
    """Shared vectors with daemons/hams_net_core (tests/vectors/boundary.json): the Rust decision must equal the rendered chain."""

    def test_vectors(self):
        # Tests [@ANCHOR: ham_boundary:render_ruleset]
        path = os.path.join(os.path.dirname(__file__), "..", "daemons", "hams_net_core", "tests", "vectors", "boundary.json")
        with open(path, encoding="utf-8") as handle:
            vectors = json.load(handle)
        for case in vectors["configs"]:
            text = ham_boundary.render_ruleset(case["config"])
            for flow in case["flows"]:
                self.assertEqual(evaluate(text, flow), flow["verdict"], (case["config"], flow))
        for config in vectors["bad_configs"]:
            with self.assertRaises(ValueError, msg=config):
                ham_boundary.render_ruleset(config)
