# -*- coding: utf-8 -*-
# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
from odoo.tests import tagged
from odoo.addons.zero_sudo.tests.real_transaction import RealTransactionCase

STOCK_KEYS = ("website.layout", "website.homepage", "web.frontend_layout")


@tagged("post_install", "-at_install")
class TestMemberPageKey(RealTransactionCase):
    """Tests [@ANCHOR: test_member_page_key_cannot_shadow_stock_view]"""

    def setUp(self):
        super().setUp()
        self.member = self.env["res.users"].create(
            {
                "name": "Key Member",
                "login": "keymember",
                "email": "keymember@example.com",
                "website_slug": "key-member",
                "group_ids": [(6, 0, [
                    self.env.ref("base.group_portal").id,
                    self.env.ref("user_websites.group_user_websites_user").id,
                ])],
            }
        )

    def _stock_ids(self):
        View = self.env["ir.ui.view"]
        return {k: View.search([("key", "=", k)]).ids for k in STOCK_KEYS}

    def test_create_with_stock_key_does_not_shadow(self):
        before = self._stock_ids()
        for key in STOCK_KEYS:
            page = self.env["website.page"].with_user(self.member).create(
                {
                    "url": f"/key-member/{key.replace('.', '-')}",
                    "name": "Mine",
                    "type": "qweb",
                    "owner_user_id": self.member.id,
                    "key": key,
                    "arch": "<t t-name='x'><div>mine</div></t>",
                }
            )
            self.assertNotEqual(page.with_env(self.env).view_id.key, key)
            self.assertFalse(page.with_env(self.env).view_id.key in STOCK_KEYS)
        self.assertEqual(self._stock_ids(), before)

    def test_write_stock_key_does_not_shadow(self):
        before = self._stock_ids()
        page = self.env["website.page"].with_user(self.member).create(
            {
                "url": "/key-member/p",
                "name": "Mine",
                "type": "qweb",
                "owner_user_id": self.member.id,
                "arch": "<t t-name='x'><div>mine</div></t>",
            }
        )
        own_key = page.with_env(self.env).view_id.key
        # create() hands back a record in the service account's env; write as the member, as RPC does.
        page.with_user(self.member).write({"key": "website.layout"})
        self.assertNotIn(page.with_env(self.env).view_id.key, STOCK_KEYS)
        self.assertEqual(page.with_env(self.env).view_id.key, own_key)
        self.assertEqual(self._stock_ids(), before)

    def test_context_website_id_cannot_shadow_on_that_website(self):
        # A website-specific view beats the generic one of the same key, and an RPC caller chooses its context.
        website = self.env.ref("website.default_website")
        View = self.env["ir.ui.view"].with_context(website_id=website.id)
        stock = View._get_cached_template_info("website.layout")["id"]
        self.env["website.page"].with_user(self.member).with_context(website_id=website.id).create(
            {
                "url": "/key-member/shadow",
                "name": "Mine",
                "type": "qweb",
                "owner_user_id": self.member.id,
                "key": "website.layout",
                "arch": "<t t-name='x'><div>mine</div></t>",
            }
        )
        self.env.registry.clear_cache("templates")
        self.assertEqual(View._get_cached_template_info("website.layout")["id"], stock)
