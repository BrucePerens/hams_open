# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
# -*- coding: utf-8 -*-
"""A blog post title may carry bold and italic: stored cleaned beside the plain title, shown on the post page and the
index, while everything that needs a plain name keeps the plain one."""
import uuid

from odoo.tests import tagged
from odoo.addons.zero_sudo.tests.common import HamsHttpCase
from odoo.addons.user_websites.models.member_html import sanitize_headline


@tagged("post_install", "-at_install")
class TestBlogRichHeadline(HamsHttpCase):
    def test_sanitize_headline(self):
        # [@ANCHOR: test_sanitize_headline]
        # Tests [@ANCHOR: user_websites:sanitize_headline]
        # Tests [@ANCHOR: user_websites:fn_headline_pieces]
        self.assertEqual(sanitize_headline("Big <b>news</b> <i onclick=x>today</i>"), ("Big <strong>news</strong> <em>today</em>", "Big news today"))
        self.assertEqual(sanitize_headline("<script>alert(1)</script>A <u>B</u> &amp; <a href='javascript:x'>C</a>"), (False, "A B & C"))
        self.assertEqual(sanitize_headline("a <b><i>x</i></b>\n  y")[0], "a <strong><em>x</em></strong> y")
        self.assertEqual(sanitize_headline(None), (False, ""))
        # A comment (Word and Outlook paste conditional comments) is not headline text.
        self.assertEqual(sanitize_headline("a<!-- hidden -->b <b>x</b>"), ("ab <strong>x</strong>", "ab x"))
        self.assertEqual(sanitize_headline("A<!--[if gte mso 9]>x<![endif]--> B"), (False, "A B"))

    def _post(self, **extra):
        uid = uuid.uuid4().hex[:8]
        owner = self.env["res.users"].create(
            {"name": f"Head {uid}", "login": f"head_{uid}", "email": f"head_{uid}@example.com", "website_slug": f"head_{uid}"}
        )
        blog = self.env["blog.blog"].create({"name": f"Head Blog {uid}", "website_id": self.env["website"].get_current_website().id, "owner_user_id": owner.id})
        post = self.env["blog.post"].create(
            {"name": f"Plain {uid}", "blog_id": blog.id, "owner_user_id": owner.id, "is_published": True, "content": "<p>body</p>", **extra}
        )
        return uid, blog, post

    def test_blog_post_headline_vals(self):
        # [@ANCHOR: test_blog_post_headline_vals]
        # Tests [@ANCHOR: user_websites:blog_post_headline_vals]
        uid, _blog, post = self._post(name_html=f"Rich <b>{uuid.uuid4().hex[:6]}</b> <script>x</script>")
        self.assertTrue(post.name.startswith("Rich "))
        self.assertNotIn("script", post.name_html)
        self.assertIn("<strong>", post.name_html)
        post.write({"name": f"Renamed {uid}"})
        self.assertFalse(post.name_html, "a plain rename drops the old bold and italic")
        post.write({"name_html": f"<i>Again {uid}</i>"})
        self.assertEqual((post.name, post.name_html), (f"Again {uid}", f"<em>Again {uid}</em>"))

    def test_headline_widget_renders_rich_title(self):
        # [@ANCHOR: test_headline_widget_renders_rich_title]
        # Tests [@ANCHOR: user_websites:qweb_headline]
        # Tests [@ANCHOR: user_websites:fn_headline_record_to_html]
        uid, blog, post = self._post(name_html="Hello <b>bold</b> <i>it</i>")
        self.env.flush_all()
        slug = self.env["ir.http"]._slug
        page = self.url_open(f"/blog/{slug(blog)}/{slug(post)}").text
        self.assertIn("Hello <strong>bold</strong> <em>it</em>", page)
        index = self.url_open(f"/{post.owner_user_id.website_slug}/blog").text
        self.assertIn("Hello <strong>bold</strong> <em>it</em>", index)
        # The page title and the open-graph title stay plain.
        self.assertIn("<title>Hello bold it", page.replace("\n", ""))
        self.assertNotIn('og:title" content="Hello <', page)

    def test_blog_post_edit_title_keeps_bold_italic(self):
        # [@ANCHOR: test_blog_post_edit_title_keeps_bold_italic]
        # Tests [@ANCHOR: user_websites:COMM_blog_post_edit_submit]
        # Tests [@ANCHOR: user_websites:UX_HEADLINE_EDITOR]
        uid, _blog, post = self._post()
        owner = post.owner_user_id
        owner.password = "pw-" + uid
        self.authenticate(owner.login, "pw-" + uid)
        form = self.url_open(f"/blog_post/edit/{post.id}").text
        self.assertIn('data-uw-headline="1"', form)
        token = form.split('name="csrf_token" value="')[1].split('"')[0]
        r = self.url_open(
            f"/blog_post/edit/submit/{post.id}",
            data={"csrf_token": token, "name": "ignored", "name_html": "A <b>B</b> <img src=x onerror=y>", "content": "<p>x</p>", "is_published": "on"},
        )
        self.assertEqual(r.status_code, 200)
        post.invalidate_recordset()
        self.assertEqual((post.name, post.name_html), ("A B", "A <strong>B</strong>"))
        form = self.url_open(f"/blog_post/edit/{post.id}").text
        self.assertIn("A &lt;strong&gt;B&lt;/strong&gt;", form)
