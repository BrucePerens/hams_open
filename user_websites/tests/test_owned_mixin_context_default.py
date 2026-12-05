# -*- coding: utf-8 -*-
# Copyright © Bruce Perens K6BP. All Rights Reserved. This software is proprietary and confidential.
"""A `default_user_websites_group_id` in the context must not put a member's record in a group they are not in."""
from odoo.exceptions import AccessError, UserError, ValidationError
from odoo.service.model import call_kw
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase
from odoo.tests.common import tagged


@tagged("post_install", "-at_install")
class TestOwnedMixinContextDefault(HamsTransactionCase):
    def test_a_context_default_cannot_make_a_blog_a_group_the_member_is_not_in_owns(self):
        member = self.env["res.users"].create(
            {"name": "cdg_uw", "login": "cdg_uw", "website_slug": "cdg-uw",
             "group_ids": [(6, 0, [self.env.ref("base.group_portal").id, self.env.ref("user_websites.group_user_websites_user").id])]}
        )
        group = self.env["user.websites.group"].create({"name": "CDG Group", "website_slug": "cdg-group"})
        model = self.env["blog.blog"].with_user(member)
        try:
            made = model.browse(call_kw(model, "create", [{"name": "CDG Blog"}], {"context": {"default_user_websites_group_id": group.id}}))
            self.env.flush_all()
        except (AccessError, UserError, ValidationError):
            return
        self.assertFalse(made.user_websites_group_id)
