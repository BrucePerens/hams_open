# -*- coding: utf-8 -*-
# This file is part of hams_open, an open source module.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Group `backup` of hams_module_secrets_from_store: the backup encryption key is read from the secret store, never
from the environment, and a missing store entry is a loud error. Test values only. Story:
zero_sudo/docs/stories/secret_store_tier_a.md ("Module secrets")."""

import os
from unittest import mock

from cryptography.fernet import Fernet
from odoo.tests.common import TransactionCase, tagged

from odoo.addons.zero_sudo.daemon import secret_store as ss
from odoo.addons.zero_sudo.models import module_secrets as ms
from odoo.addons.zero_sudo.tests.common import SafePatchMixin


class _DictBackend:
    label = "test"

    def __init__(self, values):
        self.values = values

    def get(self, name):
        return self.values.get(ss.check_name(name))


@tagged("post_install", "-at_install")
class TestBackupKeyFromStore(TransactionCase, SafePatchMixin):

    def setUp(self):
        super().setUp()
        self.config = self.env["backup.config"]
        self.store_key = Fernet.generate_key().decode()
        self.env_key = Fernet.generate_key().decode()
        self.store_values = {ms.BACKUP_KEY_NAME: self.store_key}
        self.safe_patch_object(
            ms, "module_secret_store", side_effect=lambda: ss.SecretStore([_DictBackend(self.store_values)]))

    def _group(self, on):
        self.safe_patch_object(ms, "enabled_groups", return_value=frozenset({"backup"}) if on else frozenset())

    def test_group_is_known(self):
        self.assertEqual(ms.enabled_groups({ms.FLAG_OPTION: "backup"}), frozenset({"backup"}))

    def test_group_off_reads_the_environment(self):
        # Tests [@ANCHOR: zero_sudo:module_secrets_backup_key_from_store]
        # Tests [@ANCHOR: backup_management:get_fernet]
        self._group(False)
        self.assertIsNone(ms.backup_key_from_store())
        with mock.patch.dict(os.environ, {"ODOO_BACKUP_CRYPTO_KEY": self.env_key}):
            token = self.config._get_fernet().encrypt(b"x")
            self.assertEqual(Fernet(self.env_key.encode()).decrypt(token), b"x")

    def test_group_on_uses_the_store_key_not_the_environment(self):
        # Tests [@ANCHOR: zero_sudo:module_secrets_backup_key_from_store]
        self._group(True)
        with mock.patch.dict(os.environ, {"ODOO_BACKUP_CRYPTO_KEY": self.env_key, "HAMS_CRYPTO_KEY": self.env_key}):
            token = self.config._get_fernet().encrypt(b"x")
        self.assertEqual(Fernet(self.store_key.encode()).decrypt(token), b"x")

    def test_group_on_with_a_missing_entry_is_an_error_not_a_fall_back(self):
        # Tests [@ANCHOR: zero_sudo:module_secrets_backup_key_from_store]
        self._group(True)
        self.store_values.clear()
        with mock.patch.dict(os.environ, {"ODOO_BACKUP_CRYPTO_KEY": self.env_key}):
            with self.assertRaises(ss.SecretNotFound):
                self.config._get_fernet()

    def test_group_on_with_an_empty_entry_is_an_error(self):
        # Tests [@ANCHOR: zero_sudo:module_secrets_backup_key_from_store]
        self._group(True)
        self.store_values[ms.BACKUP_KEY_NAME] = ""
        with self.assertRaises(ss.SecretNotFound):
            ms.backup_key_from_store()
