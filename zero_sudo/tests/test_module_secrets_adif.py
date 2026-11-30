# -*- coding: utf-8 -*-
# This file is part of hams_open, an open source module.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Group `adif` of hams_module_secrets_from_store: each member's ADIF signing key is derived from one store entry and a
per-member salt kept in the database, so the database never holds a key. Test values only. Story:
zero_sudo/docs/stories/secret_store_tier_a.md ("Module secrets")."""

from odoo.tests.common import BaseCase, tagged

from odoo.addons.zero_sudo.daemon import member_keys, secret_operations as ops, secret_store as ss
from odoo.addons.zero_sudo.models import module_secrets as ms
from odoo.addons.zero_sudo.tests.common import SafePatchMixin


class _DictBackend:
    label = "test"

    def __init__(self, values):
        self.values = values

    def get(self, name):
        return self.values.get(ss.check_name(name))


@tagged("post_install", "-at_install")
class TestModuleSecretsAdif(SafePatchMixin, BaseCase):

    def setUp(self):
        super().setUp()
        self.store = ss.SecretStore([_DictBackend({ms.ADIF_KEY_NAME: "test-adif-master"})])

    def test_group_is_known(self):
        # Tests [@ANCHOR: zero_sudo:module_secrets_enabled_groups]
        self.assertEqual(ms.enabled_groups({ms.FLAG_OPTION: "adif"}), frozenset({"adif"}))

    def test_key_is_the_hmac_of_member_and_salt_under_the_store_entry(self):
        # Tests [@ANCHOR: zero_sudo:member_keys_derive]
        key = member_keys.derive_member_key(self.store, 7, "salt-a")
        self.assertEqual(key, ops.hmac_sign("test-adif-master", "adif|7|salt-a"))
        self.assertEqual(len(key), 64)

    def test_each_member_and_each_salt_gets_a_different_key(self):
        # Tests [@ANCHOR: zero_sudo:member_keys_derive]
        keys = {member_keys.derive_member_key(self.store, uid, salt) for uid in (7, 8) for salt in ("a", "b")}
        self.assertEqual(len(keys), 4)

    def test_a_missing_store_entry_is_a_loud_error(self):
        # Tests [@ANCHOR: zero_sudo:member_keys_derive]
        with self.assertRaises(ss.SecretNotFound):
            member_keys.derive_member_key(ss.SecretStore([_DictBackend({})]), 7, "a")

    def test_a_blank_salt_is_refused(self):
        # Tests [@ANCHOR: zero_sudo:member_keys_derive]
        with self.assertRaises(ValueError):
            member_keys.derive_member_key(self.store, 7, "")

    def test_new_salts_are_long_and_distinct(self):
        # Tests [@ANCHOR: zero_sudo:member_keys_new_salt]
        a, b = member_keys.new_salt(), member_keys.new_salt()
        self.assertNotEqual(a, b)
        self.assertGreaterEqual(len(a), 32)

    def test_module_adif_member_key_is_none_when_the_group_is_off(self):
        # Tests [@ANCHOR: zero_sudo:module_secrets_adif_member_key]
        self.assertIsNone(ms.adif_member_key(7, "a", config={}))

    def test_module_adif_member_key_derives_when_the_group_is_listed(self):
        # Tests [@ANCHOR: zero_sudo:module_secrets_adif_member_key]
        self.safe_patch_object(ms, "module_secret_store", return_value=self.store)
        key = ms.adif_member_key(7, "a", config={ms.FLAG_OPTION: "adif"})
        self.assertEqual(key, member_keys.derive_member_key(self.store, 7, "a"))
