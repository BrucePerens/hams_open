# -*- coding: utf-8 -*-
# Copyright © Bruce Perens K6BP. All Rights Reserved. This software is proprietary and confidential.
"""Utility and confirmation pages (unsubscribe) are not offered to search engines in /sitemap.xml."""
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase
from odoo.tests.common import tagged

UTILITY_PATHS = ("/unsubscribe",)


@tagged("post_install", "-at_install")
class TestSitemapUtilityPages(HamsTransactionCase):
    def test_utility_pages_are_not_in_the_sitemap(self):
        website = self.env["website"].search([], limit=1)
        listed = {page["loc"] for page in website._enumerate_pages()}
        for path in UTILITY_PATHS:
            self.assertNotIn(path, listed)


    def test_website_routes_declare_sitemap(self):
        """Core logs 'No Sitemap value provided for controller' for every listable website route of this repository
        that leaves `sitemap` out, at every sitemap.xml build (135 warnings a day on hams1). Say True or False."""
        website = self.env["website"].search([], limit=1)
        missing = set()
        for rule in self.env["ir.http"].routing_map().iter_rules():
            code_file = rule.endpoint.original_endpoint.__code__.co_filename
            if "/hams_open/" in code_file and "sitemap" not in rule.endpoint.routing and website.rule_is_enumerable(rule):
                missing.add(rule.rule)
        self.assertFalse(missing, "website routes without an explicit sitemap value: %s" % sorted(missing))
