# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
"""A manual article links its glossary words (docs/stories/glossary_links.md)."""
from odoo.addons.zero_sudo.tests.common import HamsHttpCase
from odoo.tests.common import tagged

ROWS = [("Ionosphere", "The layer of the upper air that bends radio waves.", ""), ("SWR", "Standing wave ratio.", "")]


@tagged("post_install", "-at_install")
class TestManualGlossaryLinks(HamsHttpCase):
    # [@ANCHOR: test_manual_article_links_glossary_words]
    def test_manual_article_links_glossary_words(self):
        # Tests [@ANCHOR: knowledge:glossary_qweb_helper]
        model = type(self.env["knowledge.glossary"])
        original = model._rows, model._fingerprint
        model._rows = lambda self: ROWS
        model._fingerprint = lambda self: ("manual test",)

        def restore():
            model._rows, model._fingerprint = original
        self.addCleanup(restore)
        article = self.env["knowledge.article"].create({
            "name": "Glossary Manual Test", "is_published": True,
            "body": "<div><h2>Bands</h2><p>The ionosphere and the ionosphere again; SWR too, and <a href='/manual'>the ionosphere</a>.</p>"
                    "<h2>More</h2><p>The ionosphere once more.</p></div>"})
        page = self.url_open(article.website_url).text
        self.assertEqual(page.count("href='/glossary#term-ionosphere'"), 2, "once in each section, never inside a link")
        self.assertIn("href='/glossary#term-swr'", page)
        self.assertIn("The layer of the upper air that bends radio waves.", page)
        self.assertIn("aria-describedby='glossary-def-", page)
