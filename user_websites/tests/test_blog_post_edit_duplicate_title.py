# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
"""Saving a post under the title of another of the owner's posts answers in the editor, keeping what was typed."""
import uuid

import odoo.http
from odoo.tests import tagged
from odoo.addons.zero_sudo.tests.common import HamsHttpCase


@tagged("post_install", "-at_install")
class TestBlogPostEditDuplicateTitle(HamsHttpCase):
    # Tests [@ANCHOR: user_websites:COMM_blog_post_edit_submit]
    def test_a_duplicate_title_is_a_400_in_the_editor_with_the_typed_text(self):
        unique = uuid.uuid4().hex[:8]
        website = self.env["website"].search([], limit=1)
        user = self.env["res.users"].create({
            "name": f"Dup {unique}", "login": f"dup_{unique}", "password": "dup", "email": f"dup_{unique}@example.com",
            "website_slug": f"dup-{unique}",
            "group_ids": [(6, 0, [self.env.ref("base.group_portal").id, self.env.ref("user_websites.group_user_websites_user").id])],
        })
        blog = self.env["blog.blog"].create({"name": "B", "owner_user_id": user.id, "website_id": website.id})
        make = lambda name: self.env["blog.post"].create(
            {"name": name, "blog_id": blog.id, "owner_user_id": user.id, "website_id": website.id}
        )
        make("One")
        two = make("Two")
        self.authenticate(user.login, "dup")
        response = self.url_open(
            f"/blog_post/edit/submit/{two.id}",
            data={"csrf_token": odoo.http.Request.csrf_token(self), "name": "One", "content": "<p>words I typed</p>"},
            method="POST",
            allow_redirects=False,
        )
        self.assertEqual(response.status_code, 400, response.text[:300])
        self.assertIn("already have a post with that title", response.text)
        self.assertIn("words I typed", response.text)
        self.assertEqual(self.env["blog.post"].browse(two.id).name, "Two")
