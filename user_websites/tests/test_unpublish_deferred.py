# -*- coding: utf-8 -*-
# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""The unpublish of a member's or group's content is queued for after the commit in every mode, tests included."""
from odoo.tests.common import tagged
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase


@tagged("post_install", "-at_install")
class TestUnpublishDeferred(HamsTransactionCase):

    # Tests [@ANCHOR: user_websites:COMM_action_suspend_group_websites]
    def test_group_suspension_only_queues_the_unpublish(self):
        group = self.env["user.websites.group"].create({"name": "Deferred Group", "website_slug": "deferred-group"})
        blog = self.env["blog.blog"].create({"name": "Deferred Blog"})
        post = self.env["blog.post"].create(
            {"name": "Post", "blog_id": blog.id, "user_websites_group_id": group.id, "is_published": True}
        )
        queued = len(self.env.cr.postcommit._funcs)
        group.action_suspend_group_websites()
        self.assertTrue(group.is_suspended_from_websites)
        self.assertGreater(len(self.env.cr.postcommit._funcs), queued)
        self.assertTrue(post.is_published, "nothing is unpublished before the suspension commits")

    # Tests [@ANCHOR: user_websites:COMM_async_unpublish_content]
    def test_archiving_a_user_only_queues_the_unpublish(self):
        user = self.env["res.users"].create(
            {
                "name": "Deferred Member",
                "login": "deferred_member",
                "group_ids": [(6, 0, [self.env.ref("base.group_portal").id])],
            }
        )
        blog = self.env["blog.blog"].create({"name": "Deferred Blog"})
        post = self.env["blog.post"].create(
            {"name": "Post", "blog_id": blog.id, "owner_user_id": user.id, "is_published": True}
        )
        queued = len(self.env.cr.postcommit._funcs)
        user.write({"active": False})
        self.assertGreater(len(self.env.cr.postcommit._funcs), queued)
        self.assertTrue(post.is_published, "nothing is unpublished before the deactivation commits")
