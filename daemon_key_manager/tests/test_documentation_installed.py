# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
# -*- coding: utf-8 -*-
"""The module's user guide is listed in the manifest and loaded as a knowledge article."""
from odoo.tests.common import tagged
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase


@tagged("post_install", "-at_install", "standard")
class TestDocumentationInstalled(HamsTransactionCase):
    # [@ANCHOR: test_documentation_installed]
    def test_documentation_installed(self):
        article = self.env["knowledge.article"].search([("name", "=", "Daemon Key Manager")])
        self.assertTrue(article)
