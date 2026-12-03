# -*- coding: utf-8 -*-
# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Shared by the tests of the pages that link glossary words: proves linking changes only the markup, never the page's own text."""
import re

from lxml import html


# [@ANCHOR: compliance:glossary_page_content]
# Verified by [@ANCHOR: test_legal_pages_link_glossary_words_and_keep_their_text]
def page_content(root):
    """The element holding the page's own content: #wrap, else <main> (Odoo's account controller serves /terms with no #wrap)."""
    return (root.xpath("//*[@id='wrap']") or root.xpath("//main"))[0]


# [@ANCHOR: compliance:glossary_page_text]
# Verified by [@ANCHOR: test_legal_pages_link_glossary_words_and_keep_their_text]
def page_text(body):
    """The words of the page's content without glossary definitions (hidden spans), as one normalised string.

    The content is #wrap where the page has one; /terms is served by Odoo's account controller, whose page has no #wrap,
    so its <main> is used.
    """
    root = html.fromstring(body)
    wrap = page_content(root)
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

    def word_on_page(body, word):
        """`word` when the page's own text has it as a whole word; else the first long lower-case word of a paragraph or list item.
        A site (hams.com) may replace a page's wording, so a test cannot count on one word being there."""
        root = html.fromstring(body)
        wrap = page_content(root)
        for hidden in wrap.xpath("//*[contains(concat(' ', normalize-space(@class), ' '), ' glossary-def ')]"):
            hidden.drop_tree()
        if re.search(r"\b%s\b" % re.escape(word), "".join(wrap.itertext()), re.I):
            return word
        for text in wrap.xpath("//p[not(ancestor::a)]/text() | //li[not(ancestor::a)]/text()"):
            found = re.search(r"\b[a-z]{7,}\b", text)
            if found:
                return found.group(0)
        return word

    plain = fetch([], ("legal-none",))
    word = word_on_page(plain, word)
    linked = fetch([(word, definition, "")], ("legal-one", url, word))
    test.assertNotIn("glossary-link", plain)
    # With the account module installed Odoo's own /terms page (no #wrap, no glossary wrapper) shadows this module's
    # template: that page links nothing, but its text must still be the same.
    if 'id="wrap"' in plain:
        test.assertIn("glossary-link", linked)
        test.assertIn("/glossary#term-", linked)
        test.assertIn(definition, linked)
    test.assertEqual(page_text(linked), page_text(plain), url)
