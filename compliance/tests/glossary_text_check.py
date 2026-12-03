# -*- coding: utf-8 -*-
# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Shared by the tests of the pages that link glossary words: proves linking changes only the markup, never the page's own text."""
import re

from lxml import html


# [@ANCHOR: compliance:glossary_page_text]
# Verified by [@ANCHOR: test_legal_pages_link_glossary_words_and_keep_their_text]
def page_text(body):
    """The words of the page's #wrap without glossary definitions (hidden spans), as one normalised string."""
    root = html.fromstring(body)
    wrap = root.get_element_by_id("wrap")
    for definition in wrap.xpath("//*[contains(concat(' ', normalize-space(@class), ' '), ' glossary-def ')]"):
        definition.drop_tree()
    return re.sub(r"\s+", " ", "".join(wrap.itertext())).strip()


# [@ANCHOR: compliance:glossary_text_check]
# Verified by [@ANCHOR: test_legal_pages_link_glossary_words_and_keep_their_text]
def check_glossary_leaves_text_alone(test, url, word, definition="A test definition."):
    """Fetch `url` with no glossary and with one entry for `word`: the entry links, and the visible text is identical."""
    glossary_model = type(test.env["knowledge.glossary"])
    original = glossary_model._rows, glossary_model._fingerprint

    def restore():
        glossary_model._rows, glossary_model._fingerprint = original
    test.addCleanup(restore)

    def fetch(rows, fingerprint):
        glossary_model._rows = lambda self: rows
        glossary_model._fingerprint = lambda self: fingerprint
        test.env.registry.clear_cache()
        response = test.url_open("%s?glossary=%d" % (url, len(fingerprint)))
        test.assertEqual(response.status_code, 200, url)
        return response.text

    plain = fetch([], ("legal-none",))
    linked = fetch([(word, definition, "")], ("legal-one", url, word))
    test.assertNotIn("glossary-link", plain)
    test.assertIn("glossary-link", linked)
    test.assertIn("/glossary#term-", linked)
    test.assertIn(definition, linked)
    test.assertEqual(page_text(linked), page_text(plain), url)
