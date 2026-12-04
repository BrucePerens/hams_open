# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
# The refusal, fallback and bad-input branches of zero_sudo's ir_module_module.py documentation
# installer. Nobody installs, upgrades or uninstalls a module through this file: it only runs from
# _register_hook (every registry load) and turns installed manifests' knowledge_docs into articles.
# These tests live in knowledge because they need the real knowledge.article model.
from odoo import api
from odoo.exceptions import AccessError
from odoo.tests.common import new_test_user, tagged

from odoo.addons.zero_sudo.tests import common

MODULE_PATH = "odoo.addons.zero_sudo.models.ir_module_module"


@tagged("post_install", "-at_install")
class TestIrModuleModuleBranches(common.HamsTransactionCase):
    def setUp(self):
        super().setUp()
        self.Module = self.env["ir.module.module"]
        self.utils = self.env["zero_sudo.security.utils"]
        self.Article = self.env["knowledge.article"]

    def _key(self, kind, name):
        return f"zero_sudo.doc_{kind}_zero_sudo_{name.replace(' ', '_')}"

    # Tests [@ANCHOR: zero_sudo:bootstrap_knowledge_docs]
    def test_missing_knowledge_service_account_falls_back_to_facility_account(self):
        asked = []

        def refuse(model, xmlid):
            asked.append(xmlid)
            raise AccessError("refused")

        self.safe_patch_object(type(self.env["ir.model.data"]), "_xmlid_to_res_id", return_value=False)
        self.safe_patch_object(type(self.utils), "_get_service_uid", refuse)
        with self.assertLogs(MODULE_PATH, "WARNING") as logs:
            self.Module._bootstrap_knowledge_docs()
        self.assertEqual(asked, ["zero_sudo.odoo_facility_service_internal"])
        self.assertIn("AccessError getting service uid", logs.output[0])

    # Tests [@ANCHOR: zero_sudo:bootstrap_knowledge_docs]
    def test_refused_facility_account_stops_the_pass_and_installs_nothing(self):
        name = "Refused Facility Doc"

        def refuse_second(model, xmlid):
            if xmlid == "zero_sudo.odoo_facility_service_internal":
                raise AccessError("refused")
            return self.env.uid

        self.safe_patch_object(type(self.utils), "_get_service_uid", refuse_second)
        with self.assertLogs(MODULE_PATH, "WARNING") as logs:
            self.Module._bootstrap_knowledge_docs()
        self.assertIn("AccessError getting facility uid", logs.output[0])
        self.assertFalse(self.Article.search([("name", "=", name)]))

    # Tests [@ANCHOR: zero_sudo:bootstrap_knowledge_docs]
    def test_without_the_knowledge_model_the_pass_is_a_no_op(self):
        real = api.Environment.__contains__

        def contains(env, model):
            return False if model == "knowledge.article" else real(env, model)

        install = self.safe_patch_object(type(self.Module), "_install_single_doc")
        contains_patch = self.safe_patch_object_cm(api.Environment, "__contains__", contains)
        contains_patch.start()
        try:
            self.Module._bootstrap_knowledge_docs()
        finally:
            contains_patch.stop()
        install.assert_not_called()

    # Tests [@ANCHOR: zero_sudo:bootstrap_knowledge_docs]
    def test_a_manifest_whose_knowledge_docs_is_not_a_list_is_skipped(self):
        real = __import__("odoo.modules.module", fromlist=["get_manifest"]).get_manifest

        def manifest(name, *args, **kwargs):
            if name == "zero_sudo":
                return {"knowledge_docs": "data/documentation.html"}
            return real(name, *args, **kwargs)

        self.safe_patch(MODULE_PATH + ".get_manifest", manifest)
        install = self.safe_patch_object(type(self.Module), "_install_single_doc")
        with self.assertLogs(MODULE_PATH, "WARNING") as logs:
            self.Module._bootstrap_knowledge_docs()
        self.assertTrue(any("zero_sudo is not a list" in line for line in logs.output))
        self.assertNotIn("zero_sudo", [call.args[2] for call in install.call_args_list])

    # Tests [@ANCHOR: zero_sudo:retire_orphan_docs]
    def test_retire_skips_unreadable_missing_and_already_internal_articles(self):
        garbage = self._key("article_id", "Garbage Id")
        gone = self._key("article_id", "Deleted Article")
        quiet = self._key("article_id", "Already Internal")
        quiet_hash = self._key("hash", "Already Internal")
        article = self.Article.create({"name": "Already Internal Doc", "body": "<p>x</p>"})
        article.write({"is_published": False, "audience": "internal"})
        stamp = article.write_date
        self.utils._set_kv(garbage, "not-a-number")
        self.utils._set_kv(gone, "2147483000")
        self.utils._set_kv(quiet, str(article.id))
        self.utils._set_kv(quiet_hash, "kept")

        self.Module._bootstrap_knowledge_docs()

        self.assertEqual(article.write_date, stamp, "An internal, unpublished article is left alone.")
        self.assertEqual(self.utils._get_kv(quiet_hash), "kept", "Its hash is not cleared.")

    # Tests [@ANCHOR: zero_sudo:install_single_doc]
    def test_unsafe_or_missing_paths_install_nothing(self):
        before = self.Article.search_count([])
        for path in (None, "", "../zero_sudo/data/documentation.html", "data/../../knowledge/__manifest__.py"):
            self.Module._install_single_doc(self.utils, self.Article, "zero_sudo", {"name": "Unsafe", "path": path})
        # An absolute path skips os.path.join's base entirely and lands outside the module directory.
        self.Module._install_single_doc(
            self.utils, self.Article, "zero_sudo", {"name": "Unsafe", "path": "/etc/hostname"}
        )
        self.assertEqual(self.Article.search_count([]), before)
        self.assertFalse(self.utils._get_kv(self._key("article_id", "Unsafe")))

    # Tests [@ANCHOR: zero_sudo:install_single_doc]
    def test_a_missing_doc_file_is_logged_and_skipped(self):
        doc_info = {"name": "Missing File Doc", "path": "data/no_such_file.html"}
        with self.assertLogs(MODULE_PATH, "ERROR") as logs:
            self.Module._install_single_doc(self.utils, self.Article, "zero_sudo", doc_info)
        self.assertIn("Failed to load doc file data/no_such_file.html", logs.output[0])
        self.assertFalse(self.Article.search([("name", "=", "Missing File Doc")]))

    # Tests [@ANCHOR: zero_sudo:install_single_doc]
    def test_an_integer_sequence_is_stored_and_a_bool_is_ignored(self):
        doc_info = {"name": "Sequenced Doc", "path": "data/documentation.html", "sequence": 3}
        self.Module._install_single_doc(self.utils, self.Article, "zero_sudo", doc_info)
        article = self.Article.browse(int(self.utils._get_kv(self._key("article_id", "Sequenced Doc"))))
        self.assertEqual(article.sequence, 3)

        doc_info = {"name": "Bool Sequence Doc", "path": "data/documentation.html", "sequence": True}
        self.Module._install_single_doc(self.utils, self.Article, "zero_sudo", doc_info)
        article = self.Article.browse(int(self.utils._get_kv(self._key("article_id", "Bool Sequence Doc"))))
        self.assertNotEqual(article.sequence, 1)

    # Tests [@ANCHOR: zero_sudo:install_single_doc]
    def test_a_garbled_stored_article_id_creates_a_fresh_article(self):
        name = "Garbled Id Doc"
        doc_info = {"name": name, "path": "data/documentation.html"}
        self.Module._install_single_doc(
            self.utils, self.Article, "zero_sudo", doc_info, {}, {self._key("article_id", name): "garbage"}
        )
        article = self.Article.browse(int(self.utils._get_kv(self._key("article_id", name))))
        self.assertEqual(article.name, name)

    # Tests [@ANCHOR: zero_sudo:install_single_doc]
    def test_a_plain_internal_user_cannot_install_a_doc_as_themselves(self):
        user = new_test_user(self.env, login="doc_plain_user", groups="base.group_user")
        Article = self.Article.with_user(user)
        doc_info = {"name": "Plain User Doc", "path": "data/documentation.html", "public": True}
        with self.assertRaises(AccessError):
            self.Module.with_user(user)._install_single_doc(self.utils, Article, "zero_sudo", doc_info)
        self.assertFalse(self.Article.search([("name", "=", "Plain User Doc")]))
