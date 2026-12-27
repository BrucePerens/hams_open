# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
# -*- coding: utf-8 -*-
from odoo.tests.common import tagged
from odoo.addons.edge_cache.models.ir_http import STATEFUL_REQUEST_COOKIES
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

    def test_bypass_covers_every_cookie_the_origin_treats_as_stateful(self):
        # The origin refuses to mark a response cacheable for these request cookies; the edge rule must
        # bypass for the same ones, or Cloudflare caches (or serves from cache) a per-visitor page.
        bypass = self.env.ref("cloudflare.cache_rule_bypass_session")
        for name in STATEFUL_REQUEST_COOKIES:
            self.assertIn(f'(http.cookie contains "{name}")', bypass.expression)

    def test_pushed_public_html_rule_is_negated_by_every_stateful_cookie(self):
        # Tests [@ANCHOR: cloudflare:COMM_cache_build_ruleset_rules]
        website = self.env["website"].get_current_website()
        svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid("cloudflare.user_cloudflare_waf")
        rules = self.env["cloudflare.config.manager"].with_user(svc_uid)._build_cache_ruleset_rules(website)
        by_name = {r["description"]: r for r in rules}
        cache = by_name[self.env.ref("cloudflare.cache_rule_public_html").name]
        bypass = by_name[self.env.ref("cloudflare.cache_rule_bypass_session").name]
        self.assertIs(bypass["action_parameters"]["cache"], False)
        self.assertEqual(rules.index(bypass), min(rules.index(bypass), rules.index(cache)), "bypass first")
        self.assertTrue(cache["expression"].startswith("not ("), "cache rule must exclude the bypass match")
        for name in STATEFUL_REQUEST_COOKIES:
            self.assertIn(name, cache["expression"])
