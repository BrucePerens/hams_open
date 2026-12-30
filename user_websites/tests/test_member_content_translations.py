# -*- coding: utf-8 -*-
# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""A member's content is cleaned in every language, not only the one being edited.

[@ANCHOR: user_websites:test_member_content_translations]
"""
import json
import uuid
from hashlib import sha256

from odoo.exceptions import AccessError
from odoo.modules.module import load_script
from odoo.tests.common import tagged
from odoo.addons.zero_sudo.tests.common import HamsHttpCase

# Harmless markers, not working code: what matters is that the attribute or element is removed.
ACTIVE = 'Hello <span class="x" onclick="void(0)">.</span>'


@tagged("post_install", "-at_install")
class TestMemberContentTranslations(HamsHttpCase):
    def setUp(self):
        super().setUp()
        self.env["res.lang"]._activate_lang("fr_FR")
        unique = uuid.uuid4().hex[:8]
        self.login = f"trmember_{unique}"
        self.member = self.env["res.users"].create({
            "name": f"Tr Member {unique}",
            "login": self.login,
            "password": "trmember",
            "email": f"{self.login}@example.com",
            "website_slug": f"trmember-{unique}",
            "group_ids": [(6, 0, [
                self.env.ref("base.group_portal").id,
                self.env.ref("user_websites.group_user_websites_user").id,
            ])],
        })
        blog = self.env["blog.blog"].create({"name": f"Tr blog {unique}", "owner_user_id": self.member.id})
        self.blog = self.env["blog.blog"].browse(blog.id)
        self.post = self.env["blog.post"].with_user(self.member).create({
            "name": f"Tr post {unique}",
            "blog_id": blog.id,
            "owner_user_id": self.member.id,
            "content": "<p>Hello</p>",
        })
        self.post = self.env["blog.post"].browse(self.post.id)

    def _stored(self):
        self.env.flush_all()
        self.env.cr.execute("SELECT content FROM blog_post WHERE id = %s", (self.post.id,))
        return self.env.cr.fetchone()[0]

    def _assert_clean_but_translated(self, lang="fr_FR"):
        stored = self._stored()
        self.assertNotIn("onclick", json.dumps(stored))
        self.assertIn("Hello", stored[lang])

    def test_01_translation_route(self):
        # Tests [@ANCHOR: user_websites:blog_post_translation_sanitize]
        self.authenticate(self.login, "trmember")
        response = self.url_open(
            "/website/field/translation/update",
            data=json.dumps({"jsonrpc": "2.0", "params": {
                "model": "blog.post", "record_id": self.post.id, "field_name": "content",
                "translations": {"fr_FR": {sha256(b"Hello").hexdigest(): ACTIVE}},
            }}),
            headers={"Content-Type": "application/json"},
        )
        self.assertEqual(response.status_code, 200)
        self.assertNotIn("error", response.json())
        self._assert_clean_but_translated()

    def test_02_orm_call_every_language(self):
        # Tests [@ANCHOR: user_websites:blog_post_translation_sanitize]
        post = self.post.with_user(self.member)
        post.update_field_translations("content", {"fr_FR": {"Hello": ACTIVE}})
        self._assert_clean_but_translated()
        post.update_field_translations("content", {"en_US": {"Hello": ACTIVE}}, source_lang="fr_FR")
        self.assertNotIn("onclick", json.dumps(self._stored()))

    def test_03_plain_translation_is_kept(self):
        post = self.post.with_user(self.member)
        post.update_field_translations("content", {"fr_FR": {"Hello": 'Bonjour & <strong>salut</strong>'}})
        self.assertIn("Bonjour &amp; <strong>salut</strong>", self._stored()["fr_FR"])

    def _store_dirty(self, content):
        self.env.flush_all()
        self.env.cr.execute("UPDATE blog_post SET content = %s WHERE id = %s", (json.dumps(content), self.post.id))
        self.env.invalidate_all()

    def test_04_clean_stored_translations(self):
        # Tests [@ANCHOR: user_websites:stored_content_exempt]
        # Tests [@ANCHOR: user_websites:stored_content_inventory]
        # Tests [@ANCHOR: user_websites:stored_content_clean]
        # Tests [@ANCHOR: user_websites:stored_content_member_owned]
        # Tests [@ANCHOR: user_websites:clean_stored_translations]
        clean_en = "<p>Hello</p>"
        self._store_dirty({"en_US": clean_en, "fr_FR": f"<p>{ACTIVE}</p>"})
        Post = self.env["blog.post"]
        dry = Post._clean_stored_translations(dry_run=True)
        self.assertIn((self.post.id, "fr_FR"), [(r["id"], r["lang"]) for r in dry])
        self.assertIn("onclick", self._stored()["fr_FR"])
        done = Post._clean_stored_translations()
        self.assertIn((self.post.id, "fr_FR"), [(r["id"], r["lang"]) for r in done])
        self.assertEqual(self._stored()["en_US"], clean_en)
        self._assert_clean_but_translated()
        self.assertNotIn(self.post.id, [r["id"] for r in Post._clean_stored_translations()])

    def test_05_member_cannot_translate_blog_header(self):
        # Tests [@ANCHOR: user_websites:blog_blog_translation_refused]
        self.blog.content = "<p>Hello</p>"
        with self.assertRaises(AccessError):
            self.blog.with_user(self.member).update_field_translations("content", {"fr_FR": {"Hello": ACTIVE}})

    def test_06_member_page_arch_is_not_translatable(self):
        page = self.env["website.page"].create({
            "name": "Tr page", "url": f"/{self.member.website_slug}/tr", "type": "qweb",
            "arch": "<t><p>Hello</p></t>", "owner_user_id": self.member.id,
        })
        with self.assertRaises(AccessError):
            page.with_user(self.member).update_field_translations("arch_db", {"fr_FR": {"Hello": "Bonjour"}})

    def test_07_clean_stored_blog_header(self):
        # Tests [@ANCHOR: user_websites:blog_blog_clean_stored_translations]
        self.blog.content = "<p>Hello</p>"
        self.env.flush_all()
        self.env.cr.execute(
            "UPDATE blog_blog SET content = %s WHERE id = %s",
            (json.dumps({"en_US": "<p>Hello</p>", "fr_FR": f"<p>{ACTIVE}</p>"}), self.blog.id),
        )
        self.env.invalidate_all()
        done = self.env["blog.blog"]._clean_stored_translations()
        self.assertIn((self.blog.id, "fr_FR"), [(r["id"], r["lang"]) for r in done])
        self.env.cr.execute("SELECT content FROM blog_blog WHERE id = %s", (self.blog.id,))
        self.assertNotIn("onclick", json.dumps(self.env.cr.fetchone()[0]))

    def test_08_migration_cleans_and_can_run_again(self):
        self._store_dirty({"en_US": "<p>Hello</p>", "fr_FR": f"<p>{ACTIVE}</p>"})
        migration = load_script("user_websites/migrations/0.15/post-migration.py", "user_websites_0_15")
        migration.migrate(self.env.cr, "19.0.0.14")
        self.env.invalidate_all()
        self._assert_clean_but_translated()
        once = self._stored()
        migration.migrate(self.env.cr, "19.0.0.14")
        self.assertEqual(self._stored(), once)
