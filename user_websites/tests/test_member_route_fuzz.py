# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
"""Hostile input to the signed-in member routes of user_websites: another member's site slug and page, post and image ids, ids past
the database integer range, text with a NUL, unicode and long values. None may answer 5xx, and member A may not change member B's
site."""
from urllib.parse import quote

import odoo.http
from odoo.tests import tagged

from odoo.addons.zero_sudo.tests.common import HamsHttpCase

BIG_IDS = ["0", "1", str(2 ** 31 - 1), str(2 ** 31), str(10 ** 12), "9" * 40, "9" * 5000]
HOSTILE_TEXT = ["", "\x00", "a\x00b", "x" * 200000, "‮evil", "\U0001F4A5" * 300, "' OR 1=1 --", "<script>1</script>", "%s%(x)s{0}",
                "/my/site/x\r\nSet-Cookie: a=b", "//evil.example", "-1", "1e999", "../../x"]


@tagged("post_install", "-at_install")
class TestUserWebsitesMemberRouteFuzz(HamsHttpCase):

    def setUp(self):
        super().setUp()
        portal = self.env.ref("base.group_portal").id
        uw_user = self.env.ref("user_websites.group_user_websites_user").id
        self.owner, self.other = self.env["res.users"].create([
            {"name": login.title(), "login": login, "email": f"{login}@example.com", "website_slug": login,
             "group_ids": [(6, 0, [portal, uw_user])]}
            for login in ("fuzzone", "fuzztwo")
        ])
        self.other_page = self.env["website.page"].create({
            "url": "/fuzztwo/about", "name": "Two About", "type": "qweb", "owner_user_id": self.other.id, "website_published": True,
            "arch": '<t name="A" t-name="user_websites.page_fuzztwo_about"><t t-call="user_websites.template_default_home">'
                    '<div id="wrap" class="oe_structure"><p>Two</p></div></t></t>'})
        blog = self.env["blog.blog"].create({"name": "Two blog", "owner_user_id": self.other.id})
        self.other_post = self.env["blog.post"].create({
            "name": "Two post", "blog_id": blog.id, "owner_user_id": self.other.id, "is_published": True, "content": "<p>two</p>"})
        self.env.flush_all()

    def _csrf(self):
        return {"csrf_token": odoo.http.Request.csrf_token(self)}

    def test_user_websites_member_routes_never_answer_5xx_to_hostile_input(self):
        # Tests [@ANCHOR: user_websites:COMM_owner_page_save]
        # Tests [@ANCHOR: user_websites:COMM_owner_page_edit]
        # Tests [@ANCHOR: user_websites:COMM_owner_page_publish]
        # Tests [@ANCHOR: user_websites:COMM_owner_post_publish]
        # Tests [@ANCHOR: user_websites:COMM_owner_delete]
        # Tests [@ANCHOR: user_websites:COMM_owner_delete_confirm]
        # Tests [@ANCHOR: user_websites:COMM_owner_restore]
        # Tests [@ANCHOR: user_websites:COMM_owner_image_upload]
        # Tests [@ANCHOR: user_websites:COMM_blog_post_edit]
        # Tests [@ANCHOR: user_websites:COMM_blog_post_edit_submit]
        # Tests [@ANCHOR: UX_SUBMIT_APPEAL]
        # Tests [@ANCHOR: UX_SUBSCRIBE]
        self.authenticate("fuzzone", "fuzzone")
        failures = []

        def hit(method, path, data=None):
            if method == "GET":
                response = self.url_open(path, allow_redirects=False)
            else:
                response = self.url_open(path, data=dict(data or {}, **self._csrf()), allow_redirects=False)
            if response.status_code >= 500:
                failures.append((method, path[:90], {k: str(v)[:20] for k, v in (data or {}).items()}, response.status_code))

        slug = "fuzzone"
        base = f"/my/site/{slug}"
        for ident in BIG_IDS:
            for kind in ("page", "post"):
                hit("GET", f"{base}/{kind}/{ident}/delete")
                hit("POST", f"{base}/{kind}/{ident}/delete")
                hit("POST", f"{base}/{kind}/{ident}/restore")
            hit("GET", f"{base}/page/{ident}")
            hit("POST", f"{base}/page/{ident}/publish", {"publish": "1"})
            hit("POST", f"{base}/post/{ident}/publish", {"publish": "1"})
            hit("GET", f"/blog_post/edit/{ident}")
            hit("POST", f"/blog_post/edit/submit/{ident}", {"name": "t", "content": "<p>x</p>"})
            hit("POST", f"{base}/page/save", {"page_id": ident, "title": "t", "content": "<p>x</p>"})
            hit("POST", "/website/submit_appeal", {"reason": "r", "group_id": ident})
        for text in HOSTILE_TEXT:
            quoted = quote(text, safe="")
            for prefix in ("/my/site/", "/"):
                hit("GET", f"{prefix}{quoted}" if prefix != "/" else f"/{quoted}/blog")
            hit("GET", f"/my/site/{quoted}")
            hit("GET", f"/my/site/{quoted}/page/new")
            hit("GET", f"{base}/page/new?title={quoted}&page_slug={quoted}")
            hit("POST", f"/my/site/{quoted}/page/save", {"title": "t"})
            hit("POST", f"/{quoted}/create_site")
            hit("POST", f"/{quoted}/create_blog")
            hit("POST", f"/{quoted}/create_blog_post")
            hit("POST", f"/{quoted}/subscribe")
            hit("POST", f"/my/site/{quoted}/image", {"json_reply": "1"})
            hit("POST", f"{base}/page/save", {"title": text, "page_slug": text, "content": text, "is_published": text})
            hit("POST", f"{base}/page/save", {"title": "t", "page_slug": text, "content": text, "page_id": text})
            hit("POST", f"{base}/page/{self.other_page.id}/publish", {"publish": text, "next": text})
            hit("POST", f"{base}/image", {"json_reply": text})
            hit("POST", f"/blog_post/edit/submit/{self.other_post.id}", {"name": text, "content": text})
            hit("POST", "/website/submit_appeal", {"reason": text, "group_id": text})
            hit("POST", f"/{slug}/create_blog_post", {"name": text, "content": text, "blog_id": text, "title": text})
            hit("POST", f"/{slug}/create_blog", {"name": text, "blog_name": text})
            hit("POST", f"/{slug}/create_site", {"name": text, "title": text})
        self.assertEqual(failures, [])

    def test_member_cannot_change_another_members_site_through_the_owner_routes(self):
        # Tests [@ANCHOR: user_websites:COMM_owner_page_save]
        # Tests [@ANCHOR: user_websites:COMM_owner_page_publish]
        # Tests [@ANCHOR: user_websites:COMM_owner_post_publish]
        # Tests [@ANCHOR: user_websites:COMM_owner_delete]
        # Tests [@ANCHOR: user_websites:COMM_blog_post_edit_submit]
        self.authenticate("fuzzone", "fuzzone")
        page, post = self.other_page, self.other_post
        for site in ("fuzzone", "fuzztwo"):
            base = f"/my/site/{site}"
            for path, data in (
                (f"{base}/page/{page.id}/publish", {"publish": "0"}),
                (f"{base}/post/{post.id}/publish", {"publish": "0"}),
                (f"{base}/page/{page.id}/delete", {}),
                (f"{base}/post/{post.id}/delete", {}),
                (f"{base}/page/save", {"page_id": str(page.id), "title": "Hijacked", "content": "<p>mine</p>"}),
                (f"/blog_post/edit/submit/{post.id}", {"name": "Hijacked", "content": "<p>mine</p>"}),
            ):
                response = self.url_open(path, data=dict(data, **self._csrf()), allow_redirects=False)
                self.assertLess(response.status_code, 500, path)
        self.env.invalidate_all()
        self.assertTrue(page.website_published)
        self.assertTrue(page.active)
        self.assertEqual(page.name, "Two About")
        self.assertTrue(post.is_published)
        self.assertTrue(post.active)
        self.assertEqual(post.name, "Two post")
        self.assertEqual(self.env["website.page"].search_count([("name", "=", "Hijacked")]), 0)
        for path in (f"/my/site/fuzztwo", f"/my/site/fuzztwo/page/{page.id}", f"/my/site/fuzzone/page/{page.id}",
                     f"/my/site/fuzzone/page/new?x=1", f"/blog_post/edit/{post.id}"):
            body = self.url_open(path, allow_redirects=True).text
            self.assertNotIn("Two About", body, path)
            self.assertNotIn("<p>two</p>", body, path)
