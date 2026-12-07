# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
# -*- coding: utf-8 -*-
from odoo.tests.common import tagged
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase


@tagged("post_install", "-at_install")
class TestCacheRulesSeed(HamsTransactionCase):
    # Tests [@ANCHOR: cloudflare:COMM_seed_html_cache_rules]
    def test_seeded_rows_bypass_session_cookie_then_cache_honouring_origin(self):
        bypass = self.env.ref("cloudflare.cache_rule_bypass_session")
        cache = self.env.ref("cloudflare.cache_rule_public_html")
        self.assertEqual(bypass.action, "bypass")
        self.assertIn("session_id", bypass.expression)
        self.assertEqual(cache.action, "cache")
        self.assertEqual(cache.expression, "true")
        self.assertEqual(cache.edge_cache_ttl, 0, "0 defers to the origin's Cloudflare-CDN-Cache-Control")
        self.assertLess(bypass.sequence, cache.sequence)
        self.assertFalse(bypass.website_id or cache.website_id, "rows apply to every website")
