# -*- coding: utf-8 -*-
# This file is part of hams_open, an open source module.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""The documentation loader's install flow (ir.module.module): which manifests it reads, what it writes for each document.

The test database has no knowledge module, so the loader's body never ran in the zero_sudo suite (measured 2026-12-10: 90
of 200 statements of models/ir_module_module.py unrun). The Article model is a stand-in; the files and manifests are real.
"""
from unittest.mock import MagicMock

from odoo.api import Environment
from odoo.tests.common import tagged

from odoo.addons.zero_sudo.models import ir_module_module
from odoo.addons.zero_sudo.models.ir_module_module import DOC_INSTALL_VERSION
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase

_PUBLIC_DOC = {"name": "Core Guide", "path": "data/documentation.html", "public": True, "help_topic": "Security", "sequence": 3}


def _record(exists):
    record = MagicMock(id=7)
    record.exists.return_value = exists
    return record


def _article_model(fields=("audience", "help_topic"), recorded=None):
    """A stand-in for knowledge.article: `browse()` is the empty set, `browse(id)` is `recorded` (default: a deleted article)."""
    article = MagicMock()
    article._fields = {name: 1 for name in fields}
    empty = MagicMock()
    empty.__bool__.return_value = False
    article.browse.side_effect = lambda *ids: recorded or _record(False) if ids else empty
    article.create.return_value = MagicMock(id=41)
    return article


@tagged("post_install", "-at_install")
class TestDocInstallFlow(HamsTransactionCase):

    def setUp(self):
        super().setUp()
        self.Module = self.env["ir.module.module"]
        self.utils = MagicMock()

    def test_install_creates_a_member_article_and_records_hash_and_id(self):
        # Tests [@ANCHOR: zero_sudo:install_single_doc]
        article = _article_model()
        self.Module._install_single_doc(self.utils, article, "zero_sudo", _PUBLIC_DOC, {}, {})
        vals = article.create.call_args.args[0]
        self.assertEqual(vals["name"], "Core Guide")
        self.assertTrue(vals["is_published"])
        self.assertEqual((vals["internal_permission"], vals["audience"], vals["help_topic"], vals["sequence"]), ("read", "member", "Security", 3))
        keys = [call.args[0] for call in self.utils._set_kv.call_args_list]
        self.assertEqual(keys, ["zero_sudo.doc_hash_zero_sudo_Core_Guide", "zero_sudo.doc_article_id_zero_sudo_Core_Guide"])
        self.assertEqual(self.utils._set_kv.call_args_list[1].args[1], "41")

    def test_unchanged_document_is_not_written_again(self):
        # Tests [@ANCHOR: zero_sudo:install_single_doc]
        article = _article_model()
        self.Module._install_single_doc(self.utils, article, "zero_sudo", _PUBLIC_DOC, {}, {})
        stored = self.utils._set_kv.call_args_list[0].args[1]
        again, article2 = MagicMock(), _article_model()
        self.Module._install_single_doc(again, article2, "zero_sudo", _PUBLIC_DOC, {"zero_sudo.doc_hash_zero_sudo_Core_Guide": stored}, {})
        article2.create.assert_not_called()
        again._set_kv.assert_not_called()

    def test_without_preloaded_values_the_stored_ones_are_read_one_by_one(self):
        # Tests [@ANCHOR: zero_sudo:install_single_doc]
        article = _article_model()
        self.utils._get_kv.return_value = None
        self.Module._install_single_doc(self.utils, article, "zero_sudo", _PUBLIC_DOC)
        self.assertEqual([call.args[0] for call in self.utils._get_kv.call_args_list],
                         ["zero_sudo.doc_hash_zero_sudo_Core_Guide", "zero_sudo.doc_article_id_zero_sudo_Core_Guide"])
        article.create.assert_called_once()

    def test_a_recorded_article_is_updated_in_place_and_a_deleted_one_is_made_again(self):
        # Tests [@ANCHOR: zero_sudo:install_single_doc]
        key = "zero_sudo.doc_article_id_zero_sudo_Core_Guide"
        kept = _record(True)
        article = _article_model(recorded=kept)
        self.Module._install_single_doc(self.utils, article, "zero_sudo", _PUBLIC_DOC, {}, {key: "7"})
        kept.write.assert_called_once()
        article.create.assert_not_called()
        self.assertEqual(self.utils._set_kv.call_args_list[1].args[1], "7")
        # The recorded article was deleted since: a new one is created. A junk recorded id is ignored the same way.
        for recorded in ("7", "junk"):
            gone, fresh = MagicMock(), _article_model()
            self.Module._install_single_doc(gone, fresh, "zero_sudo", _PUBLIC_DOC, {}, {key: recorded})
            fresh.create.assert_called_once()

    def test_a_developer_document_cannot_be_public_even_when_asked(self):
        # Tests [@ANCHOR: zero_sudo:install_single_doc]
        article = _article_model()
        doc = {"name": "Readme", "path": "README.md", "public": True}
        with self.assertLogs("odoo.addons.zero_sudo.models.ir_module_module", level="ERROR") as logs:
            self.Module._install_single_doc(self.utils, article, "zero_sudo", doc, {}, {})
        self.assertIn("cannot be for members", logs.output[0])
        vals = article.create.call_args.args[0]
        self.assertFalse(vals["is_published"])
        self.assertEqual((vals["internal_permission"], vals["audience"], vals["help_topic"]), ("none", "internal", False))
        # A markdown file is stored as sanitized HTML.
        self.assertIn("<h1", vals["body"])
        self.assertNotIn("\n# ", vals["body"])

    def test_without_the_audience_and_topic_fields_those_are_not_written(self):
        # Tests [@ANCHOR: zero_sudo:install_single_doc]
        article = _article_model(fields=())
        self.Module._install_single_doc(self.utils, article, "zero_sudo", {"name": "Plain", "path": "data/documentation.html"}, {}, {})
        vals = article.create.call_args.args[0]
        self.assertNotIn("audience", vals)
        self.assertNotIn("help_topic", vals)
        self.assertNotIn("sequence", vals)

    def test_a_changed_manifest_entry_changes_the_hash(self):
        # Tests [@ANCHOR: zero_sudo:install_single_doc]
        hashes = []
        for public in (True, False):
            utils = MagicMock()
            self.Module._install_single_doc(utils, _article_model(), "zero_sudo", dict(_PUBLIC_DOC, public=public), {}, {})
            hashes.append(utils._set_kv.call_args_list[0].args[1])
        self.assertNotEqual(*hashes)
        self.assertTrue(DOC_INSTALL_VERSION)

    def _with_article_model(self, article):
        original_contains, original_getitem = Environment.__contains__, Environment.__getitem__
        self.safe_patch_object(
            Environment, "__contains__", lambda env, name: name == "knowledge.article" or original_contains(env, name)
        )
        self.safe_patch_object(
            Environment, "__getitem__", lambda env, name: article if name == "knowledge.article" else original_getitem(env, name)
        )

    def test_bootstrap_installs_listed_documents_and_skips_the_rest(self):
        # Tests [@ANCHOR: zero_sudo:bootstrap_knowledge_docs]
        article = MagicMock()
        article.with_user.return_value.with_context.return_value = article
        self._with_article_model(article)
        manifests = {
            "base": {"knowledge_docs": "not a list"},
            "web": {"knowledge_docs": [{"name": "Web Guide", "path": "a.html"}, {"path": "b.html"}]},
        }
        installed = []
        retired = []
        self.safe_patch_object(type(self.Module), "_install_single_doc", lambda rec, utils, art, mod, info, hashes, ids: installed.append((mod, info.get("name"))))
        self.safe_patch_object(type(self.Module), "_retire_orphan_docs", lambda rec, utils, art, env_svc, keys: retired.append(set(keys)))
        self.safe_patch_object(ir_module_module, "get_manifest", lambda name: manifests.get(name))
        with self.assertLogs("odoo.addons.zero_sudo.models.ir_module_module", level="WARNING") as logs:
            self.Module._bootstrap_knowledge_docs()
        self.assertIn("knowledge_docs in module base is not a list", logs.output[0])
        self.assertEqual(installed, [("web", "Web Guide"), ("web", None)])
        self.assertEqual(retired, [{"zero_sudo.doc_article_id_web_Web_Guide", "zero_sudo.doc_article_id_web_web_Documentation"}])
