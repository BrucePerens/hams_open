# -*- coding: utf-8 -*-
# Part of Odoo. See LICENSE file for full copyright and licensing details.
#
# This file is part of hams_open, an open source module.
# License: AGPL-3.0

from odoo.tests.common import BaseCase
from odoo.tests import tagged
from odoo.addons.edge_routing.utils import (
    RESERVED_SLUGS,
    language_slugs,
    reserved_slug_words,
    routed_first_segments,
    slugify,
)
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase
from odoo.exceptions import ValidationError


@tagged("post_install", "-at_install")
class TestUtils(BaseCase):
    # [@ANCHOR: edge_routing:test_utils_slugify]

    # Tests [@ANCHOR: edge_routing:utils_slugify]
    """
    Exhaustive unit tests for the custom slugify utility function to ensure
    URL safety regardless of user input.
    """

    def test_01_standard_slugify(self):
        self.assertEqual(slugify("Hello World"), "hello-world")
        self.assertEqual(slugify("My Test Page"), "my-test-page")

    def test_02_special_characters(self):
        self.assertEqual(slugify("C@f# é & R*staurant!"), "c-f-e-r-staurant")
        self.assertEqual(slugify("Hello_World-2026"), "hello-world-2026")

    def test_03_unicode_normalization(self):
        self.assertEqual(slugify("München"), "munchen")
        self.assertEqual(slugify("résumé"), "resume")

    def test_04_empty_and_null_inputs(self):
        self.assertEqual(slugify(None), "")
        self.assertEqual(slugify(""), "")
        self.assertEqual(slugify("   "), "")

    def test_05_max_length_truncation(self):
        long_string = "This is a very long string that should be truncated"
        # 10 chars: "this-is-a-" -> rstrip('-') -> "this-is-a"
        self.assertEqual(slugify(long_string, max_length=10), "this-is-a")
        self.assertEqual(slugify(long_string, max_length=5), "this")

    def test_06_leading_and_trailing_hyphens(self):
        self.assertEqual(slugify("---Test---"), "test")
        self.assertEqual(slugify("!@#Test!@#"), "test")


@tagged("post_install", "-at_install")
class TestDirectoryPathsAreReserved(BaseCase):
    def test_top_level_directory_paths_are_not_claimable_as_vanity_slugs(self):
        """/repeaters and /elmers are real site paths (the repeater directory and the Elmer finder)."""
        self.assertLessEqual({"repeaters", "elmers"}, RESERVED_SLUGS)

    def test_training_area_words_are_reserved(self):
        """/training is the Training area (courses, glossary, Morse Academy); /auxcomm is its old address and still redirects."""
        self.assertLessEqual({"training", "auxcomm"}, RESERVED_SLUGS)
        self.assertIn(slugify("Training"), RESERVED_SLUGS)


@tagged("post_install", "-at_install")
class TestReservedWordsFromTheLiveSystem(HamsTransactionCase):
    """Slug words that come from installed languages and the routing map, not the fixed list."""

    def _activate(self, *codes):
        for code in codes:
            self.env["res.lang"]._activate_lang(code)
        self.env.registry.clear_cache()

    def test_language_codes_are_not_slugs(self):
        # [@ANCHOR: test_language_codes_are_not_slugs]
        # Tests [@ANCHOR: edge_routing:language_slugs]
        self._activate("pt_BR", "fr_FR")
        words = language_slugs(self.env)
        # The full code, lower-cased, and the bare language prefix.
        self.assertLessEqual({"pt_br", "pt", "fr_fr", "fr", "en_us", "en"}, words)
        self.assertEqual(words, {w.lower() for w in words})
        # The URL code Odoo really routes with is reserved too.
        for code in ("pt_BR", "fr_FR"):
            url_code = self.env["res.lang"]._get_data(code=code).url_code
            self.assertIn(url_code.lower(), words)

    def test_language_prefix_cannot_be_claimed_as_a_site_slug(self):
        # Tests [@ANCHOR: edge_routing:language_slugs]
        # Tests [@ANCHOR: edge_routing:COMM_mixin_create]
        self._activate("pt_BR")
        words = reserved_slug_words(self.env)
        self.assertLessEqual({"pt", "en"}, words)
        users = self.env["res.users"]
        for i, slug in enumerate(("pt", "PT", "en")):
            with self.subTest(slug=slug), self.assertRaises(ValidationError):
                users.create({
                    "name": "Lang Prefix %d" % i,
                    "login": "lang_prefix_%d@example.com" % i,
                    "website_slug": slug,
                })
                self.env.flush_all()

    def test_a_generated_slug_that_is_a_language_prefix_gets_a_suffix(self):
        # Tests [@ANCHOR: edge_routing:language_slugs]
        self._activate("pt_BR")
        self.assertEqual(self.env["res.users"]._generate_unique_slug("PT"), "pt-1")

    def test_pt_br_is_reserved_by_its_url_code_and_its_code_but_not_its_hyphenated_spelling(self):
        # Tests [@ANCHOR: edge_routing:language_slugs]
        # Odoo routes /pt/ (url code, with pt_BR the only Portuguese) and redirects the alias /pt_BR/; it does not
        # treat /pt-br/ as a language, so a site named pt-br does not shadow anything and stays claimable.
        self._activate("pt_BR")
        self.assertEqual(self.env["res.lang"]._get_data(code="pt_BR").url_code, "pt")
        words = reserved_slug_words(self.env)
        self.assertLessEqual({"pt", "pt_br"}, words)
        self.assertNotIn(slugify("pt_BR"), words)
        self.assertEqual(self.env["res.users"]._generate_unique_slug("pt_BR"), "pt-br")

    def test_routed_first_segments_are_reserved(self):
        # [@ANCHOR: test_routed_first_segments_are_reserved]
        # Tests [@ANCHOR: edge_routing:routed_first_segments]
        # Tests [@ANCHOR: edge_routing:reserved_slug_words]
        words = routed_first_segments(self.env)
        self.assertIn("web", words)
        self.assertNotIn("static", words)
        self.assertEqual(words, {w.lower() for w in words})
        self.assertLessEqual(words, reserved_slug_words(self.env))
        self.assertLessEqual(RESERVED_SLUGS, reserved_slug_words(self.env))
        # Same routing map, same cached answer.
        self.assertIs(routed_first_segments(self.env), words)

    def test_routed_first_segments_is_empty_while_modules_are_loading(self):
        # Tests [@ANCHOR: edge_routing:routed_first_segments]
        registry = self.env.registry
        registry.loaded = False
        try:
            self.assertEqual(routed_first_segments(self.env), frozenset())
        finally:
            registry.loaded = True
