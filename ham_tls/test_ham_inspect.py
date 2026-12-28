# SPDX-License-Identifier: AGPL-3.0-or-later
"""Tests for the nftables table that feeds the RF packet inspector (HAM-0003, HAM-0023)."""
import pathlib
import re
import unittest

import ham_boundary
import ham_inspect

HERE = pathlib.Path(__file__).resolve().parent
SHIPPED = HERE.parent / "daemons" / "hams_flow_inspect" / "hams_inspect.nft"


class InspectTableTests(unittest.TestCase):
    # Tests [@ANCHOR: ham_inspect:render_inspect_table]
    def setUp(self):
        self.text = ham_inspect.render_inspect_table({"rf_ifaces": ["wlan0-mesh"]})

    def queue_rules(self):
        return [l.strip() for l in self.text.splitlines() if "queue num" in l]

    def test_the_shipped_file_is_the_rendered_one_with_no_interface(self):
        self.assertEqual(SHIPPED.read_text(), ham_inspect.render_inspect_table())

    def test_every_queue_rule_names_the_rf_set_so_a_host_without_rf_matches_nothing(self):
        rules = self.queue_rules()
        self.assertTrue(rules)
        for r in rules:
            self.assertRegex(r, r"^[io]ifname @rf_ifaces ")
        self.assertIn("elements = { \"wlan0-mesh\" }", self.text)
        self.assertNotIn("elements", ham_inspect.render_inspect_table())

    def test_the_queue_has_no_bypass_so_it_fails_closed(self):
        self.assertNotIn("bypass", self.text)
        self.assertTrue(all(r.endswith("queue num 97") for r in self.queue_rules()))

    def test_mesh_transit_is_excluded_before_any_queue_rule_in_forward(self):
        fwd = self.text.split("chain queue_forward")[1].split("chain queue_output")[0]
        self.assertLess(fwd.index("iifname @rf_ifaces oifname @rf_ifaces return"), fwd.index("queue num"))

    def test_only_flows_not_yet_passed_are_queued_and_the_pass_bit_is_copied_in_a_later_chain(self):
        for r in self.queue_rules():
            self.assertIn("ct mark & 0x80000000 == 0", r)
        self.assertIn("priority -11", self.text)
        marks = [l.strip() for l in self.text.splitlines() if "ct mark set" in l]
        self.assertTrue(marks)
        for m in marks:
            self.assertRegex(m, r"^[io]ifname @rf_ifaces meta mark & 0x80000000 != 0 ct mark set ct mark \| 0x80000000$")
        self.assertEqual(self.text.count("priority -9"), 3)

    def test_the_inspected_ports_are_in_the_boundary_allow_list_and_none_is_an_encrypted_one(self):
        boundary = ham_boundary.render_ruleset()
        allowed_tcp = {int(p) for p in re.search(r"tcp dport \{ ([\d, ]+) \} accept", boundary).group(1).split(", ")}
        allowed_udp = {int(p) for p in re.search(r"udp dport \{ ([\d, ]+) \} accept", boundary).group(1).split(", ")}
        self.assertLessEqual(set(ham_inspect.DEFAULTS["tcp_ports"]), allowed_tcp)
        self.assertLessEqual(set(ham_inspect.DEFAULTS["udp_ports"]) - {8443}, allowed_udp)  # UDP 8443 (QUAC) is inspected, not yet allowed by the boundary
        self.assertFalse(set(ham_inspect.DEFAULTS["tcp_ports"]) & set(ham_boundary.ENCRYPTED_TCP))


if __name__ == "__main__":
    unittest.main()
