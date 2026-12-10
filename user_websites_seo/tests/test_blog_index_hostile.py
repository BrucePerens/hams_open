# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
"""The member blog index with the SEO override installed, requested anonymously with hostile slugs, filters, page numbers and methods:
a clean page or a 4xx, never a server error or a traceback."""
import uuid

from odoo.tests import tagged

from odoo.addons.zero_sudo.tests.common import HamsHttpCase

HOSTILE = ["", "x", "A" * 900, "%00", "' OR '1'='1", "../../etc/passwd", "%E2%80%AE", "99999999999999999999999", "-1", "0", "2026-13-45"]


@tagged("post_install", "-at_install")
class TestBlogIndexHostile(HamsHttpCase):
    def setUp(self):
        super().setUp()
        unique = uuid.uuid4().hex[:8]
        self.owner = self.env["res.users"].create({
            "name": "Seo Hostile %s" % unique, "login": "seo_hostile_%s" % unique, "website_slug": "seo-hostile-%s" % unique,
            "group_ids": [(6, 0, [self.env.ref("base.group_portal").id])]})

    def _get(self, path):
        response = self.url_open(path, allow_redirects=False)
        self.assertLess(response.status_code, 500, (path[:120], response.status_code))
        self.assertNotIn("Traceback", response.text, path[:120])

    # Tests [@ANCHOR: user_websites_seo_main_user_websites_seocontroller]
    def test_hostile_query_values_and_page_numbers(self):
        self.authenticate(None, None)
        for base in ("/%s/blog" % self.owner.website_slug, "/%s/blog/" % self.owner.website_slug, "/nobody-here-zz/blog"):
            for value in HOSTILE:
                self._get("%s?tag=%s&search=%s&date_begin=%s&date_end=%s&page=%s" % ((base,) + (value,) * 5))
        for page in ("0", "-1", "99999999999999999999999", "1"):
            self._get("/%s/blog/page/%s" % (self.owner.website_slug, page))
        for slug in ("%00", "A" * 400, "..", "%E2%80%AE"):
            self._get("/%s/blog" % slug)

    def test_wrong_methods(self):
        self.authenticate(None, None)
        for method in ("POST", "PUT", "DELETE", "PATCH"):
            response = self.opener.request(method, self.base_url() + "/%s/blog" % self.owner.website_slug, allow_redirects=False)
            self.assertLess(response.status_code, 500, method)
