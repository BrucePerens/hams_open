# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
"""The stock blog list asked for a page before the first: a visitor's `/blog/page/-1` made SQL `LIMIT -n` and a server error."""
from odoo.tests import tagged

from odoo.addons.zero_sudo.tests.common import HamsHttpCase


@tagged("post_install", "-at_install")
class TestStockBlogNegativePage(HamsHttpCase):
    def setUp(self):
        super().setUp()
        website = self.env["website"].search([], limit=1)
        blog = self.env["blog.blog"].create({"name": "Stock Negative Page Blog", "website_id": website.id})
        self.env["blog.post"].create({"name": "Stock post", "blog_id": blog.id, "is_published": True, "website_id": website.id})

    # Tests [@ANCHOR: user_websites:COMM_stock_blog_redirects]
    def test_a_page_before_the_first_or_not_a_number_is_the_first_page_not_a_server_error(self):
        for path in ("/blog/page/-1", "/blog/page/-99999", "/blog/page/0", "/blog?page=-5", "/blog?page=abc", "/blog?page=-1&search=x"):
            response = self.url_open(path, allow_redirects=False)
            self.assertLess(response.status_code, 500, (path, response.status_code))
