# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
"""The glossary linker's rules (glossary_linker.py) on strings, and the provider and QWeb helper (models/knowledge_glossary.py)."""
import time

from odoo.addons.zero_sudo.tests.common import HamsTransactionCase
from odoo.tests.common import BaseCase, tagged

from odoo.addons.knowledge.glossary_linker import GlossaryIndex, GlossaryLinker, anchors, index_keys, term_slug

ROWS = [
    ("Solar Flux Index (SFI)", "Radio noise from the Sun at 10.7 cm.", ""),
    ("Solar flux", "The Sun's radio output.", ""),
    ("Ionosphere", "The layer of the upper air that bends radio waves.", ""),
    ("Ap", "The daily geomagnetic index.", ""),
    ("D-layer absorption", "Loss of signal in the lowest ionosphere layer.", ""),
    ('Quote "x"', 'He said "hi" & <b>left</b>.', ""),
]
LINKER = GlossaryLinker(ROWS)


def linked(html):
    return LINKER.link(html)


@tagged("post_install", "-at_install")
class TestGlossaryLinker(BaseCase):
    # [@ANCHOR: test_glossary_linker_links_a_word_after_an_entity]
    def test_links_a_word_that_follows_an_entity(self):
        # Tests [@ANCHOR: knowledge:glossary_linker_class]
        # A word typed right after &nbsp; (or any entity) is a word; only a match that starts inside an entity is refused.
        self.assertIn("class='glossary-term", linked("<p>Check&nbsp;ionosphere now.</p>"))

    # [@ANCHOR: test_glossary_linker_links_first_mention_per_section]
    def test_links_the_first_mention_in_each_section_only(self):
        # Tests [@ANCHOR: knowledge:glossary_linker_link]
        # Tests [@ANCHOR: knowledge:glossary_linker_class]
        out = linked("<h2>A</h2><p>The ionosphere, then the Ionosphere.</p><h2>B</h2><p>The ionosphere again.</p>")
        self.assertEqual(out.count("<a class='glossary-term glossary-link'"), 2)
        self.assertIn("The <a class='glossary-term glossary-link' href='/glossary#term-ionosphere' aria-describedby='glossary-def-1'>"
                      "ionosphere</a><span class='glossary-def' id='glossary-def-1' hidden>The layer of the upper air that bends "
                      "radio waves.</span>, then the Ionosphere.", out)
        self.assertIn("<h2>B</h2><p>The <a class='glossary-term glossary-link'", out)

    def test_whole_words_case_insensitive_and_plural(self):
        # Tests [@ANCHOR: knowledge:glossary_linker_init]
        self.assertEqual(linked("<p>ionospheric</p>"), "<p>ionospheric</p>")
        self.assertIn(">IONOSPHERE</a>", linked("<p>IONOSPHERE</p>"))
        self.assertIn(">ionospheres</a>", linked("<p>ionospheres</p>"))
        self.assertIn(">D layer absorption</a>", linked("<p>D layer absorption</p>"))
        self.assertIn(">d-layer absorption</a>", linked("<p>a d-layer absorption</p>"))

    # [@ANCHOR: test_glossary_linker_lookup_ignores_case_plural_hyphen_and_acronym]
    def test_lookup_ignores_case_plural_hyphen_and_acronym(self):
        # Tests [@ANCHOR: knowledge:glossary_linker_canonical]
        # Tests [@ANCHOR: knowledge:glossary_linker_index]
        # Tests [@ANCHOR: knowledge:glossary_linker_index_init]
        # Tests [@ANCHOR: knowledge:glossary_linker_index_lookup]
        # Tests [@ANCHOR: knowledge:glossary_linker_variants]
        # Tests [@ANCHOR: knowledge:glossary_linker_paren_split]
        # Tests [@ANCHOR: knowledge:glossary_linker_term_slug]
        # Tests [@ANCHOR: knowledge:glossary_linker_anchors]
        # Tests [@ANCHOR: knowledge:glossary_linker_index_keys]
        index = GlossaryIndex([("Incident Command System (ICS)", "How to run an incident.", ""), ("Ohm's Law", "V = I R.", ""),
                               ("Ohm", "The unit of resistance.", ""), ("Battery", "Stores energy.", ""), ("Elmers", "See Elmer.", "Elmer"),
                               ("Elmer", "A mentor.", "")])
        for word, name in (("incident command system", "Incident Command System (ICS)"), ("ICS", "Incident Command System (ICS)"),
                           ("ohm\\ law", "Ohm's Law"), ("Ohms", "Ohm"), ("The Batteries", "Battery"), ("elmer", "Elmer"),
                           ("standing wave ratio (swr", None), ("Zorp", None), ("", None)):
            found = index.lookup(word)
            self.assertEqual(found and found[0], name, word)
        self.assertEqual(index.lookup("Elmers")[1], "A mentor.")
        self.assertEqual(sorted(key for key, _surfaces in index_keys(index) if key.startswith("ics")), ["ics"])
        self.assertEqual(term_slug("Solar Flux Index (SFI)"), "solar-flux-index-sfi")
        self.assertEqual(anchors(["Solar Flux"]), {"solar flux": "term-solar-flux"})

    def test_longest_term_wins(self):
        out = linked("<p>The solar flux index (SFI) and the solar flux.</p>")
        self.assertIn("#term-solar-flux-index-sfi", out)
        self.assertIn(">solar flux index (SFI)</a>", out)
        self.assertIn("#term-solar-flux'", out)

    def test_a_short_term_matches_only_as_the_glossary_writes_it(self):
        # Tests [@ANCHOR: knowledge:glossary_linker_match_entry]
        self.assertIn(">SFI</a>", linked("<p>SFI is up.</p>"))
        self.assertNotIn("glossary", linked("<p>sfi is up. I ap, you ap.</p>"))
        self.assertIn(">Ap</a>", linked("<p>Ap is 5.</p>"))

    def test_nothing_is_linked_in_a_skip_zone_or_an_attribute(self):
        zones = ["<h3>ionosphere</h3>", "<a href='/x'>ionosphere</a>", "<code>ionosphere</code>", "<pre>ionosphere</pre>",
                 "<button>ionosphere</button>", "<label>ionosphere</label>", "<textarea>ionosphere</textarea>",
                 "<script>var ionosphere</script>", "<p data-no-glossary>ionosphere</p>", "<p title='ionosphere'>x</p>",
                 "<svg><text>ionosphere</text></svg>", "<p><span class='glossary-term'>ionosphere</span></p>",
                 "<!-- ionosphere -->", "<img alt='ionosphere'/>"]
        for html in zones:
            self.assertEqual(linked(html), html, html)

    def test_a_skip_zone_closing_lets_the_text_after_it_link(self):
        out = linked("<p><a href='/x'>ionosphere</a> and ionosphere <code>x</code> and the ionosphere</p>")
        self.assertEqual(out.count("class='glossary-term glossary-link'"), 1)
        self.assertIn("and <a class='glossary-term", out)

    def test_ids_use_the_prefix_and_definitions_are_escaped(self):
        out = LINKER.link("<p>quote \"x\" and ionosphere</p>", prefix="p7-")
        self.assertIn("id='p7-1'", out)
        self.assertIn("id='p7-2'", out)
        self.assertIn("He said &quot;hi&quot; &amp; &lt;b&gt;left&lt;/b&gt;.", out)

    def test_attribute_values_and_pre_code_script_style_a_are_left_exactly_alone(self):
        # Tests [@ANCHOR: knowledge:glossary_linker_link]
        for html in ('<img alt="the ionosphere" title=\'ionosphere\'>', '<p title="a > ionosphere">x</p>', '<img alt="x<y ionosphere">',
                     "<pre>ionosphere</pre><code>ionosphere</code>", "<style>.a::after{content:'ionosphere'}</style>",
                     "<script>var a = '<b>ionosphere</b>';</script>", '<a href="/x">the <b>ionosphere</b></a>'):
            self.assertEqual(linked(html), html)

    def test_a_large_document_links_in_linear_time(self):
        # Tests [@ANCHOR: knowledge:glossary_linker_link]
        # 3000 spans took 3 s when each text token scanned the open-element stack. 12000 of each shape must take well under that.
        for label, one in (("closed", "<span>word %d ionosphere</span> "), ("unclosed", "<span>word %d "), ("stray closers", "</b>word %d ")):
            html = "<p>ionosphere " + "".join(one % i for i in range(12000)) + "</p>"
            start = time.process_time()
            out = LINKER.link(html)
            self.assertLess(time.process_time() - start, 2.0, label)
            self.assertEqual(out.count("glossary-link"), 1, label)

    def test_no_rows_or_no_text_is_returned_unchanged(self):
        self.assertEqual(GlossaryLinker([]).link("<p>ionosphere</p>"), "<p>ionosphere</p>")
        self.assertEqual(linked(""), "")


@tagged("post_install", "-at_install")
class TestKnowledgeGlossaryProvider(HamsTransactionCase):
    # [@ANCHOR: test_glossary_page_interaction_is_in_the_frontend_bundle]
    def test_the_page_interaction_and_the_bubble_are_in_the_frontend_bundle(self):
        # Tests [@ANCHOR: knowledge:glossary_page_interaction]
        paths = [path for path, *_rest in self.env["ir.asset"]._get_asset_paths("web.assets_frontend", {})]
        for tail in ("/knowledge/static/src/js/glossary_page.js", "/knowledge/static/src/js/glossary_tooltip.js",
                     "/knowledge/static/src/scss/glossary.scss"):
            self.assertTrue(any(path.endswith(tail) for path in paths), tail)

    def _with_rows(self, rows, fingerprint):
        """The provider answers `rows` and `fingerprint` for the rest of the test."""
        glossary_model = type(self.env["knowledge.glossary"])
        original = glossary_model._rows, glossary_model._fingerprint
        glossary_model._rows = lambda self: rows
        glossary_model._fingerprint = lambda self: fingerprint

        def restore():
            glossary_model._rows, glossary_model._fingerprint = original
        self.addCleanup(restore)

    # [@ANCHOR: test_glossary_provider_links_and_is_empty_without_data]
    def test_without_rows_nothing_is_linked_and_the_linker_is_rebuilt_when_the_fingerprint_changes(self):
        # Tests [@ANCHOR: knowledge:glossary_provider_class]
        # Tests [@ANCHOR: knowledge:glossary_provider_link]
        # Tests [@ANCHOR: knowledge:glossary_provider_rows]
        # Tests [@ANCHOR: knowledge:glossary_provider_fingerprint]
        # Tests [@ANCHOR: knowledge:glossary_provider_linker]
        glossary = self.env["knowledge.glossary"]
        self._with_rows([], ("none",))
        self.assertEqual(glossary.link("<p>ionosphere</p>"), "<p>ionosphere</p>")
        self._with_rows(ROWS, ("some",))
        self.assertIn("glossary-link", glossary.link("<p>ionosphere</p>"))
        self._with_rows(ROWS[:1], ("some", "fewer"))
        self.assertEqual(glossary.link("<p>ionosphere</p>"), "<p>ionosphere</p>")

    # [@ANCHOR: test_glossary_qweb_helper_links_a_template_body]
    def test_the_qweb_helper_links_a_template_body(self):
        # Tests [@ANCHOR: knowledge:glossary_qweb_helper]
        # Tests [@ANCHOR: knowledge:glossary_qweb_class]
        self._with_rows(ROWS, ("qweb",))
        view = self.env["ir.ui.view"].create({
            "name": "glossary test page", "type": "qweb", "key": "knowledge.test_glossary_page",
            "arch": "<t t-name='knowledge.test_glossary_page'><t t-call='knowledge.glossary_linked'>"
                    "<p>The ionosphere.</p></t><t t-out='hams_glossary_link(\"&lt;p&gt;Ap&lt;/p&gt;\")'/></t>"})
        html = str(self.env["ir.qweb"]._render(view.id))
        self.assertIn("href='/glossary#term-ionosphere' aria-describedby='glossary-def-1-1'", html)
        self.assertIn("href='/glossary#term-ap' aria-describedby='glossary-def-2-1'", html)
