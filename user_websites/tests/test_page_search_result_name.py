# -*- coding: utf-8 -*-
# Copyright © Bruce Perens K6BP. SPDX-License-Identifier: AGPL-3.0-or-later
"""Site search with a page that has no name (exception ticket 261: a 500 from the autocomplete sort)."""
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase
from odoo.tests.common import tagged


@tagged("post_install", "-at_install", "user_websites")
class TestPageSearchResultName(HamsTransactionCase):
    def test_nameless_page_result_is_named_after_its_view(self):
        # [@ANCHOR: user_websites:test_page_search_result_name]
        # Tests [@ANCHOR: user_websites:page_search_result_name]
        view = self.env["ir.ui.view"].create(
            {
                "name": "Zymurgy view",
                "type": "qweb",
                "arch": "<t><div>Zymurgy</div></t>",
                "key": "user_websites.test_search_result_name_view",
            }
        )
        page = self.env["website.page"].create(
            {"url": "/zymurgy-nameless", "view_id": view.id, "website_published": True}
        )
        page.write({"name": False})
        website = self.env["website"].get_current_website()
        options = {"displayDescription": False, "displayDetail": False, "allowFuzzy": False}
        count, details, fuzzy = website._search_with_fuzzy("pages", "zymurgy", 10, "name asc", options)
        rows = [row for detail in website._search_render_results(details, 10) for row in detail["results_data"]]
        self.assertEqual([row["name"] for row in rows if row["id"] == page.id], ["Zymurgy view"])
