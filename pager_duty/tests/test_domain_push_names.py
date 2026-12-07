# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""The domain push joins its names with "," into the certbot check's target; a name holding a space, newline or ";" would be
read as more than one entry (or as an option) by whatever reads that target. Only DNS-shaped names are taken."""
from odoo.addons.zero_sudo.tests.common import HamsHttpCase
from odoo.tests.common import tagged

_IDENTITY = "domain-push-names-identity"


@tagged("post_install", "-at_install")
class TestDomainPushNames(HamsHttpCase):
    # Tests [@ANCHOR: pager_duty:update_domains]

    def setUp(self):
        super().setUp()
        self.env["ir.config_parameter"].set_param("pager_duty.domain_api_identity", _IDENTITY)

    def _push(self, domains):
        return self.url_open("/api/v1/pager_duty/update_domains", json={
            "jsonrpc": "2.0", "method": "call", "params": {"domains": domains, "api_identity": _IDENTITY}}).json()

    def test_a_name_with_a_separator_or_option_character_is_refused_and_changes_nothing(self):
        check = self.env["pager.check"].create({"name": "names certbot", "check_type": "certbot", "target": "keep.example"})
        for name in ("a b.example", "a.example\nb.example", "a.example;rm", "--opt", "a.example\t", "a/b.example", "a.example\r", "é.example"):
            with self.subTest(name=name):
                self.assertEqual(self._push([name])["result"]["status"], "error")
        self.assertEqual(check.target, "keep.example")

    def test_dns_names_including_wildcards_are_taken(self):
        self.assertEqual(self._push(["a.example", "*.b-c.example", "x_y.example"])["result"]["status"], "success")
