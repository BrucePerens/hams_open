# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
# -*- coding: utf-8 -*-
"""Blog pages of every website render no cover graphic: the post opens with the story, the
next-post teaser is a text link, and the index cards carry no cover image."""
import uuid

from odoo.tests import tagged
from odoo.addons.zero_sudo.tests.common import HamsHttpCase


@tagged("post_install", "-at_install")
class TestBlogNoCover(HamsHttpCase):
    # Tests [@ANCHOR: test_blog_no_cover_templates]
    # Tests [@ANCHOR: blog_no_cover_templates]
    def _site(self, website, host):
        uid = uuid.uuid4().hex[:8]
        owner = self.env["res.users"].create(
            {"name": f"Cover {uid}", "login": f"cover_{uid}", "email": f"cover_{uid}@example.com", "website_slug": f"cover_{uid}"}
        )
        blog = self.env["blog.blog"].create({"name": f"Cover Blog {uid}", "website_id": website.id, "owner_user_id": owner.id})
        posts = [
            self.env["blog.post"].create(
                {"name": f"Cover Post {uid} {n}", "blog_id": blog.id, "owner_user_id": owner.id, "is_published": True,
                 "content": f"<p>story-body-{uid}-{n}</p>"}
            )
            for n in range(2)
        ]
        return uid, blog, posts, ({"Host": host} if host else {})

    def _check(self, website, host):
        uid, blog, posts, headers = self._site(website, host)
        self.env.flush_all()
        newer = posts[1]
        slug = self.env["ir.http"]._slug
        for p in (posts[0], newer):
            r = self.url_open(f"/blog/{slug(blog)}/{slug(p)}", headers=headers)
            self.assertEqual(r.status_code, 200)
            self.assertIn(f"story-body-{uid}-{posts.index(p)}", r.text)
            self.assertNotIn("o_wblog_post_page_cover", r.text)
            self.assertNotIn("o_half_screen_height", r.text)
            self.assertNotIn("o_wblog_post_content_jump", r.text)
        idx = self.url_open(f"/blog/{slug(blog)}", headers=headers)
        self.assertEqual(idx.status_code, 200)
        self.assertIn(f"Cover Post {uid}", idx.text)
        self.assertNotIn("o_list_cover", idx.text)
        self.assertNotIn("o_wblog_post_page_cover", idx.text)
        self.assertNotIn("o_record_has_cover", idx.text)
        # The single-blog index (where the top banner cover would show) is served only through the member route
        # above, so also check the fully inherited index view of this website.
        view = self.env["ir.ui.view"].with_context(website_id=website.id).search(
            [("key", "=", "website_blog.blog_post_short")], order="website_id desc", limit=1
        )
        combined = view.get_combined_arch()
        self.assertIn("o_wblog_blog_top", combined)
        self.assertNotIn("record_cover", combined.replace("post_cover_image", ""))
        self.assertNotIn("o_record_has_cover", combined)

    def test_01_default_website(self):
        website = self.env["website"].get_current_website()
        self._check(website, None)

    def test_02_second_website(self):
        other = self.env["website"].create({"name": "Cover Tenant", "domain": "http://tenant-cover.test"})
        self._check(other, "tenant-cover.test")
