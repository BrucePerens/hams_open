# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
# -*- coding: utf-8 -*-
"""Every page the manifest lists under `knowledge_docs` exists on disk and is loaded as a knowledge article."""
import os

from odoo.modules.module import get_manifest, get_module_path
from odoo.tests.common import tagged
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase


@tagged("post_install", "-at_install", "standard")
class TestDocInjection(HamsTransactionCase):
    # [@ANCHOR: test_05_doc_injection]
    def test_05_doc_injection(self):
        base = get_module_path("hams_helpdesk")
        pages = get_manifest("hams_helpdesk")["knowledge_docs"]
        self.assertTrue(pages)
        for page in pages:
            with self.subTest(page=page["name"]):
                self.assertTrue(os.path.isfile(os.path.join(base, page["path"])), page["path"])
                self.assertTrue(
                    self.env["knowledge.article"].search_count([("name", "=", page["name"])]),
                    f"no knowledge article named {page['name']!r}",
                )
