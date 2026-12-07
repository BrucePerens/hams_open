# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
"""A second "New Post" click must create a second post, not hit the one-title-per-owner index."""
import uuid

import odoo.http
from odoo.tests import tagged
from odoo.addons.zero_sudo.tests.common import HamsHttpCase


@tagged("post_install", "-at_install")
class TestCreateBlogPostTwice(HamsHttpCase):
    # Tests [@ANCHOR: user_websites:COMM_create_blog_post]
    def test_a_second_new_post_gets_a_numbered_title(self):
        unique = uuid.uuid4().hex[:8]
        user = self.env["res.users"].create({
            "name": f"Twice {unique}", "login": f"twice_{unique}", "password": "twice", "email": f"twice_{unique}@example.com",
            "website_slug": f"twice-{unique}",
            "group_ids": [(6, 0, [self.env.ref("base.group_portal").id, self.env.ref("user_websites.group_user_websites_user").id])],
        })
        self.authenticate(user.login, "twice")
        for _ in range(3):
            response = self.url_open(
                f"/{user.website_slug}/create_blog_post",
                data={"csrf_token": odoo.http.Request.csrf_token(self)},
                method="POST",
                allow_redirects=False,
            )
            self.assertLess(response.status_code, 400, response.text[:300])
        names = self.env["blog.post"].search([("owner_user_id", "=", user.id)]).mapped("name")
        self.assertCountEqual(names, ["New Post", "New Post (2)", "New Post (3)"])
