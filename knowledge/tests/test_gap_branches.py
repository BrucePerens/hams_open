# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
"""Branches of the manual pages and the breadcrumb that no other test reached: markdown that cannot compile, help topics in
reading order, an article a reader may not open, and a breadcrumb through a parent the reader may not see."""
import logging

from markupsafe import Markup

from odoo.addons.knowledge.controllers import main as main_module
from odoo.addons.knowledge.controllers.main import ManualLibraryController
from odoo.addons.zero_sudo.tests.common import HamsHttpCase, HamsTransactionCase
from odoo.tests.common import tagged


@tagged("post_install", "-at_install")
class TestKnowledgeGapBranches(HamsHttpCase):
    # Tests [@ANCHOR: manual_compile_markdown]
    def test_a_body_that_is_not_html_or_will_not_compile_comes_back_as_it_was(self):
        controller = ManualLibraryController()
        self.assertEqual(controller._compile_markdown(" "), Markup(" "))  # lxml cannot parse a blank body
        body = "<p>**bold** text</p>"
        self.assertIn("<strong>bold</strong>", controller._compile_markdown(body))
        self.safe_patch_object(main_module.markdown, "markdown", side_effect=ValueError("broken"))
        with self.assertLogs(main_module._logger, level=logging.WARNING):
            self.assertEqual(controller._compile_markdown(body), Markup(body))

    # Tests [@ANCHOR: knowledge:help_topics]
    def test_help_topics_go_in_reading_order_then_other_topics_then_the_default(self):
        Article = self.env["knowledge.article"]
        made = [Article.create({"name": name, "body": "<p>x</p>", "help_topic": topic}) for name, topic in
                (("A", "Zebra topic"), ("B", "alpha topic"), ("C", "Community"), ("D", False), ("E", "Getting started and your account"))]
        order = [topic for topic, _articles in ManualLibraryController()._help_topics(Article.browse([a.id for a in made]))]
        self.assertEqual(order, ["Getting started and your account", "Community", "alpha topic", "Zebra topic", "Other guides"])

    # Tests [@ANCHOR: controller_manual_article_view]
    def test_an_article_the_reader_may_not_open_is_not_found(self):
        self.env["res.users"].create(
            {"name": "Manual Reader", "login": "manual_gap_reader", "password": "manual_gap_reader",
             "group_ids": [(6, 0, [self.env.ref("base.group_portal").id])]})
        hidden = self.env["knowledge.article"].create(
            {"name": "Hidden Gap Article", "body": "<p>secret gap text</p>", "internal_permission": "none",
             "is_published": False, "audience": "member"})
        self.authenticate("manual_gap_reader", "manual_gap_reader")
        response = self.url_open("/manual/%s" % hidden.id)
        self.assertEqual(response.status_code, 404)
        self.assertNotIn("secret gap text", response.text)


@tagged("post_install", "-at_install")
class TestBreadcrumbPreview(HamsTransactionCase):
    # Tests [@ANCHOR: manual_compute_breadcrumbs]
    def test_an_unsaved_article_shows_its_parents_and_stops_at_one_the_user_may_not_see(self):
        Article = self.env["knowledge.article"]
        grand = Article.create({"name": "Crumb Grand", "body": "<p>x</p>"})
        parent = Article.create({"name": "Crumb Parent", "body": "<p>x</p>", "parent_id": grand.id})
        preview = Article.new({"name": "Crumb Child", "parent_id": parent.id})
        self.assertEqual(preview.breadcrumb_article_ids.ids, [grand.id, parent.id])
        hidden = Article.create({"name": "Crumb Hidden", "body": "<p>x</p>", "internal_permission": "none"})
        reader = self.env["res.users"].create(
            {"name": "Crumb Reader", "login": "crumb_reader", "group_ids": [(6, 0, [self.env.ref("base.group_portal").id])]})
        stopped = Article.with_user(reader).new({"name": "Crumb Child 2", "parent_id": hidden.id})
        stopped._compute_breadcrumb_article_ids()  # the user cannot read the parent: the chain stops there instead of raising
        self.assertEqual([i.origin for i in stopped._cache["breadcrumb_article_ids"]], [hidden.id])
