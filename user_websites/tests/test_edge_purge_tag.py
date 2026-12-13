# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
"""The edge purge a page edit enqueues names a Cache-Tag the page's response really carries (explain gap G1).
Tests [@ANCHOR: user_websites:fn_ir_http_post_dispatch_site_tag]
Tests [@ANCHOR: user_websites:COMM_page_invalidate_cloudflare_cache]
"""
import uuid

from odoo.tests import tagged
from odoo.addons.zero_sudo.tests.common import HamsHttpCase


@tagged("post_install", "-at_install")
class TestEdgePurgeTag(HamsHttpCase):
    def setUp(self):
        super().setUp()
        uid = uuid.uuid4().hex[:8]
        self.website = self.env["website"].get_current_website()
        self.owner = self.env["res.users"].create(
            {
                "name": f"Purge Owner {uid}",
                "login": f"purge_{uid}",
                "email": f"purge_{uid}@example.com",
                "website_slug": f"purge{uid}",
                "group_ids": [(6, 0, [
                    self.env.ref("base.group_portal").id,
                    self.env.ref("user_websites.group_user_websites_user").id,
                ])],
            }
        )
        self.queue = self.env["cloudflare.purge.queue"]

    def _page(self, url, **extra):
        return self.env["website.page"].create(
            {"url": url, "name": url, "type": "qweb", "website_published": True,
             "website_id": self.website.id,
             "arch": '<t t-name="user_websites.purge_%s"><div>x</div></t>' % uuid.uuid4().hex[:8],
             **extra}
        )

    def _response_tags(self, path):
        # The test client carries session cookies, which keep a real response out of the edge cache;
        # force the two edge-cache gates open so the header logic under test runs.
        self.safe_patch("odoo.addons.website.models.website_page.WebsitePage._allow_to_use_cache", return_value=True)
        self.safe_patch("odoo.addons.edge_cache.models.ir_http.IrHttp._cloudflare_edge_cacheable", return_value=True)
        response = self.url_open(path)
        self.assertEqual(response.status_code, 200)
        return [t.strip() for t in response.headers.get("Cache-Tag", "").split(",")]

    # [@ANCHOR: test_edge_purge_tag_matches_response_tag]
    def test_member_page_response_carries_the_tag_its_edit_purges(self):
        slug = self.owner.website_slug
        page = self._page(f"/{slug}", owner_user_id=self.owner.id)
        tags = self._response_tags(f"/{slug}")
        self.assertIn(f"site-{slug}", tags)
        self.queue.search([]).unlink()
        page.write({"website_published": False})
        queued = self.queue.search([("purge_type", "=", "tag")]).mapped("target_item")
        self.assertTrue(set(queued) & set(tags), "the purge must name a tag the response carries")
        self.assertIn(f"site-{slug}", queued)

    def test_tenant_page_edit_enqueues_a_purge_of_its_url(self):
        url = f"/tenant-{uuid.uuid4().hex[:8]}"
        page = self._page(url)
        self.queue.search([]).unlink()
        page.write({"website_published": False})
        queued = self.queue.search([("purge_type", "=", "url")]).mapped("target_item")
        self.assertTrue(any(q.endswith(url) for q in queued), queued)
