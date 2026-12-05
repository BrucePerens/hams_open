# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
"""The public pages of member sites (`/<slug>`, `/<slug>/blog`, the report form, the unsubscribe link, the erasure notices, the domain
list), requested anonymously with normal and hostile parameters: never a server error, never a private or draft post, never a row written."""
import uuid
from urllib.parse import quote

from odoo.tests import tagged

from odoo.addons.zero_sudo.tests.common import HamsHttpCase

HOSTILE = [
    "", "x", "A" * 5000, "%00", "\x00", "' OR '1'='1", "../../etc/passwd", "%2e%2e%2f", "‮💩"[:1], "9" * 400, "-1", "0",
    "<script>alert(1)</script>", "%", "_", "*", "[]", "{}", "null", "2999-13-45", "javascript:alert(1)", "https://evil.example/",
]
SLUG_PROBES = ["nobody-here", "A" * 300, "..", "%2e%2e", "%00", "x" * 63, "-", "_", "a b", "admin", "web", "website"]
WRITE_MODELS = ["blog.post", "blog.blog", "res.users", "res.partner", "mail.message", "mail.mail"]


@tagged("post_install", "-at_install")
class TestPublicRoutesHostile(HamsHttpCase):
    def setUp(self):
        super().setUp()
        website = self.env["website"].search([], limit=1)
        unique = uuid.uuid4().hex[:8]
        self.owner = self.env["res.users"].create({
            "name": f"Hostile Owner {unique}", "login": f"hostile_{unique}", "password": "x-" + unique, "email": f"hostile_{unique}@example.com",
            "website_slug": f"hostile-{unique}",
            "group_ids": [(6, 0, [self.env.ref("base.group_portal").id, self.env.ref("user_websites.group_user_websites_user").id])],
        })
        blog = self.env["blog.blog"].create({"name": "Hostile Blog", "website_id": website.id, "owner_user_id": self.owner.id})
        self.draft = self.env["blog.post"].create({
            "name": "SECRET DRAFT TITLE", "blog_id": blog.id, "is_published": False, "website_id": website.id, "owner_user_id": self.owner.id})
        self.slug = self.owner.website_slug

    def _counts(self):
        return {m: self.env[m].with_context(active_test=False).search_count([]) for m in WRITE_MODELS}

    def _get(self, path, **kw):
        response = self.url_open(path, allow_redirects=False, **kw)
        self.assertLess(response.status_code, 500, (path[:120], response.status_code, response.text[:200]))
        self.assertNotIn("SECRET DRAFT TITLE", response.text, path[:120])
        self.assertNotIn("Traceback", response.text, path[:120])
        return response

    # Tests [@ANCHOR: user_websites:COMM_user_blog_index]
    # Tests [@ANCHOR: user_websites:COMM_user_home_fallback]
    # Tests [@ANCHOR: user_websites:COMM_user_home_legacy_redirect]
    def test_the_member_site_and_blog_pages_survive_hostile_slugs_and_parameters_and_show_no_draft(self):
        before = self._counts()
        for slug in SLUG_PROBES + [self.slug]:
            q = quote(slug, safe="")
            for tail in ("", "/home", "/blog", "/blog/", "/blog/page/1", "/blog/page/0", "/blog/page/99999999999999999999"):
                self._get(f"/{q}{tail}")
        for name in ("tag", "search", "date_begin", "date_end", "page"):
            for value in HOSTILE:
                self._get(f"/{self.slug}/blog?{name}={quote(value, safe='')}")
        self._get(f"/{self.slug}/blog?" + "&".join(f"{n}={quote(v, safe='')}" for n, v in zip(("tag", "search", "date_begin", "date_end", "page"), ["A" * 3000] * 5)))
        self.assertEqual(self._counts(), before)

    def test_an_anonymous_post_to_the_blog_and_home_routes_writes_nothing(self):
        before = self._counts()
        for path in (f"/{self.slug}", f"/{self.slug}/blog", f"/{self.slug}/blog/page/1", "/blog_post/edit/submit/%d" % self.draft.id, "/website/submit_appeal"):
            for body in ({}, {"name": "x", "content": "y"}, {"reason": "A" * 100000}, {"post_id": "x", "csrf_token": "bad"}):
                response = self.url_open(path, data=body, allow_redirects=False)
                self.assertLess(response.status_code, 500, (path, str(body)[:50], response.status_code))
                self.assertNotIn("SECRET DRAFT TITLE", response.text)
        self.draft.invalidate_recordset()
        self.assertEqual((self.draft.name, self.draft.is_published), ("SECRET DRAFT TITLE", False))
        self.assertEqual(self._counts(), before)

    # Tests [@ANCHOR: user_websites:render_report_page]
    def test_the_report_form_and_unsubscribe_and_notice_pages_take_hostile_input_without_error(self):
        before = self._counts()
        for value in HOSTILE:
            self._get("/website/report_violation?url=" + quote(value, safe=""))
        self._get("/website/report_violation", headers={"Referer": "A" * 9000})
        self._get("/website/report_violation", headers={"Referer": "\x7f<script>"})
        for model in ("res.users", "x.y", "A" * 300, "%00", ".."):
            for token in ("bad", "0" * 64, "A" * 5000, "%00", "../x"):
                self._get(f"/website/unsubscribe/{quote(model, safe='')}/1/1/1/{quote(token, safe='')}")
        self._get("/website/unsubscribe/res.users/99999999999999999999/1/1/x")
        for path in ("/privacy/erasing", "/privacy/erased", "/api/v1/user_websites/domains", "/community", "/community/page/0",
                     "/community/page/99999999999999999999", "/community?page=x", "/community?search=%00"):
            self._get(path)
        self.assertEqual(self._counts(), before)
