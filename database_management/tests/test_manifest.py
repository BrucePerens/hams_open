# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
from odoo.modules.module import Manifest
from odoo.tests.common import tagged

from odoo.addons.database_management.tests.common import HamsTransactionCase


@tagged("post_install", "-at_install")
class TestManifest(HamsTransactionCase):
    """The module is meant for every Odoo user, so its manifest describes it that way."""

    def setUp(self):
        super().setUp()
        self.manifest = Manifest.for_addon("database_management")

    def test_manifest_is_for_every_odoo_installation(self):
        self.assertNotEqual(self.manifest["category"], "Ham Radio")
        self.assertTrue(self.manifest["website"].startswith("https://"))
        self.assertGreater(len(self.manifest["description"]), 200)
        self.assertNotIn("hams", self.manifest["summary"].lower())

    def test_works_on_a_stock_odoo(self):
        # Nothing from the hams.com add-ons and nothing unused is a dependency.
        self.assertEqual(sorted(self.manifest["depends"]), ["base", "web_tour"])

    def test_ha_wizard_cluster_name_default_is_neutral(self):
        self.assertEqual(self.env["pg.ha.wizard"].default_get(["cluster_name"])["cluster_name"], "pg_cluster")
