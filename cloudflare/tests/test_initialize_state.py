# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
"""cloudflare.config.manager.initialize_cloudflare_state: first sync of the edge's WAF rules with Odoo."""
from odoo.exceptions import AccessError
from odoo.tests.common import tagged

from odoo.addons.distributed_redis_cache.redis_cache import invalidate_model_cache
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase

from ..models.config_manager import DEFAULT_WAF_RULES

BASE = "odoo.addons.cloudflare.models.config_manager."


@tagged("post_install", "-at_install")
class TestInitializeCloudflareState(HamsTransactionCase):
    def setUp(self):
        super().setUp()
        self.svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid("cloudflare.user_cloudflare_waf")
        self.website = self.env["website"].get_current_website()
        self.website.write({"cloudflare_api_token": "fake_token", "cloudflare_zone_id": "fake_zone"})
        invalidate_model_cache(self.env, "website")
        self.env["cloudflare.waf.rule"].search([("website_id", "=", self.website.id)], limit=10000).unlink()
        self.manager = self.env["cloudflare.config.manager"].with_user(self.svc_uid)
        self.rules = self.env["cloudflare.waf.rule"]

    def _mine(self):
        return self.rules.search([("website_id", "=", self.website.id)], limit=10000)

    def test_existing_remote_rules_are_backed_up_then_pulled(self):
        # Tests [@ANCHOR: cloudflare:COMM_initialize_cloudflare_state]
        remote = {"id": "rs", "rules": [{"id": "r1", "description": "Remote: one", "action": "block",
                                          "expression": "ip.src eq 1.1.1.1", "enabled": True}]}
        self.safe_patch(BASE + "get_zone_ruleset_checked").return_value = ("ok", remote)
        push = self.safe_patch_object(type(self.manager), "action_push_waf_rules")
        self.manager.initialize_cloudflare_state()
        self.assertEqual(self._mine().mapped("name"), ["Remote"])
        backup = self.env["cloudflare.config.backup"].search([("website_id", "=", self.website.id)], limit=1)
        self.assertIn("ip.src eq 1.1.1.1", backup.raw_json)
        push.assert_not_called()

    def test_an_empty_zone_is_seeded_with_the_default_rules_and_pushed(self):
        # Tests [@ANCHOR: cloudflare:COMM_initialize_cloudflare_state]
        self.safe_patch(BASE + "get_zone_ruleset_checked").return_value = ("absent", None)
        push = self.safe_patch_object(type(self.manager), "action_push_waf_rules")
        self.manager.initialize_cloudflare_state()
        self.assertEqual(sorted(self._mine().mapped("expression")), sorted(r["expression"] for r in DEFAULT_WAF_RULES))
        push.assert_called_once_with(website_id=self.website.id)

    def test_an_unreadable_zone_is_left_alone(self):
        # Tests [@ANCHOR: cloudflare:COMM_initialize_cloudflare_state]
        self.safe_patch(BASE + "get_zone_ruleset_checked").return_value = ("error", "HTTP 500")
        push = self.safe_patch_object(type(self.manager), "action_push_waf_rules")
        self.manager.initialize_cloudflare_state()
        self.assertFalse(self._mine())
        push.assert_not_called()

    def test_a_website_without_credentials_is_skipped(self):
        # Tests [@ANCHOR: cloudflare:COMM_initialize_cloudflare_state]
        self.website.write({"cloudflare_api_token": False, "cloudflare_zone_id": False})
        invalidate_model_cache(self.env, "website")
        lookup = self.safe_patch(BASE + "get_zone_ruleset_checked")
        self.manager.initialize_cloudflare_state()
        lookup.assert_not_called()

    def test_an_unprivileged_caller_is_refused_before_any_cloudflare_call(self):
        # Tests [@ANCHOR: cloudflare:COMM_initialize_cloudflare_state]
        lookup = self.safe_patch(BASE + "get_zone_ruleset_checked")
        public = self.env.ref("base.public_user")
        with self.assertRaises(AccessError):
            self.env["cloudflare.config.manager"].with_user(public).initialize_cloudflare_state()
        lookup.assert_not_called()
