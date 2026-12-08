# -*- coding: utf-8 -*-
# This file is part of hams_open, an open source module.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Branches of the documentation loader (ir.module.module) that decide what members can read."""
from unittest.mock import MagicMock

from odoo.tests.common import tagged

from odoo.addons.zero_sudo.models.ir_module_module import classify_doc_audience
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase


@tagged("post_install", "-at_install")
class TestDocLoaderBranches(HamsTransactionCase):
    def test_classify_doc_audience_rules(self):
        # Tests [@ANCHOR: zero_sudo:classify_doc_audience]
        member = {"name": "Guide", "public": True}
        self.assertEqual(classify_doc_audience("data/guide.html", member), "member")
        self.assertEqual(classify_doc_audience("data/guide.html", {"name": "Guide", "audience": "member"}), "member")
        # Unknown, an empty path, an explicit non-member audience and public=False are internal.
        self.assertEqual(classify_doc_audience("data/guide.html", {"name": "Guide"}), "internal")
        self.assertEqual(classify_doc_audience("", member), "internal")
        self.assertEqual(classify_doc_audience(None, member), "internal")
        self.assertEqual(classify_doc_audience("data/guide.html", {"name": "G", "audience": "staff"}), "internal")
        self.assertEqual(classify_doc_audience("data/guide.html", {"name": "G", "public": False}), "internal")
        # Developer-document markers win over the opt-in.
        self.assertEqual(classify_doc_audience("docs/runbooks/a.html", member), "internal")
        self.assertEqual(classify_doc_audience("docs/README.md", member), "internal")
        self.assertEqual(classify_doc_audience("data/guide.html", {"name": "Story: x", "public": True}), "internal")
        self.assertEqual(classify_doc_audience("data/guide.html", {"name": " Journey: x", "audience": "member"}), "internal")

    def test_install_single_doc_refuses_unsafe_or_missing_paths(self):
        # Tests [@ANCHOR: zero_sudo:install_single_doc]
        Module = self.env["ir.module.module"]
        article = MagicMock()
        for doc_info in ({}, {"path": "../secret.md"}, {"path": "/etc/hostname"}, {"path": "data/no_such_file.html"}):
            Module._install_single_doc(MagicMock(), article, "zero_sudo", doc_info, {}, {})
        article.create.assert_not_called()
        article.browse.assert_not_called()

    def test_retire_orphan_docs_unpublishes_only_articles_no_manifest_lists(self):
        # Tests [@ANCHOR: zero_sudo:retire_orphan_docs]
        prefix = "zero_sudo.doc_article_id_"

        def row(name, value):
            return MagicMock(key=prefix + name, value=value)

        def article(exists=True, audience="member", published=True):
            record = MagicMock()
            record.exists.return_value = exists
            record.audience, record.is_published = audience, published
            return record

        orphan, listed, gone, already = article(), article(), article(exists=False), article(audience="internal", published=False)
        by_id = {"1": orphan, "2": listed, "3": gone, "4": already}
        Article = MagicMock()
        Article._fields = {"audience": 1, "help_topic": 1}
        Article.browse.side_effect = lambda article_id: by_id[str(article_id)]
        rows = [row("orphan", "1"), row("listed", "2"), row("gone", "3"), row("already", "4"), row("bad", "x")]
        rows.append(MagicMock(key="other.key", value="9"))
        env_svc = MagicMock()
        env_svc.__getitem__.return_value.search.return_value = rows
        utils = MagicMock()
        self.env["ir.module.module"]._retire_orphan_docs(utils, Article, env_svc, {prefix + "listed"})
        orphan.write.assert_called_once_with(
            {"is_published": False, "internal_permission": "none", "audience": "internal", "help_topic": False}
        )
        for untouched in (listed, gone, already):
            untouched.write.assert_not_called()
        utils._set_kv.assert_called_once_with("zero_sudo.doc_hash_orphan", "")
