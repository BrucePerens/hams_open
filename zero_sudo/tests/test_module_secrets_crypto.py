# -*- coding: utf-8 -*-
# This file is part of hams_open, an open source module.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Group `crypto` of hams_module_secrets_from_store: HAMS_CRYPTO_KEY is read from the secret store, never from the
environment or the key file, and a missing store entry is a loud error. Test values only. Story:
zero_sudo/docs/stories/secret_store_tier_a.md ("Module secrets")."""

import os
from unittest import mock

from odoo.tests.common import TransactionCase, tagged

from odoo.addons.distributed_redis_cache import redis_cache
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
class TestModuleSecretsCrypto(TransactionCase, SafePatchMixin):

    def setUp(self):
        super().setUp()
        self.utils = self.env["zero_sudo.security.utils"]
        self.store_values = {ms.CRYPTO_KEY_NAME: "test-crypto-key-from-store"}
        self.safe_patch_object(
            ms, "module_secret_store", side_effect=lambda: ss.SecretStore([_DictBackend(self.store_values)]))

    def _group(self, on):
        self.safe_patch_object(ms, "enabled_groups", return_value=frozenset({"crypto"}) if on else frozenset())

    def test_group_is_known(self):
        # Tests [@ANCHOR: zero_sudo:module_secrets_enabled_groups]
        self.assertEqual(ms.enabled_groups({ms.FLAG_OPTION: "crypto"}), frozenset({"crypto"}))

    def test_group_off_reads_the_environment(self):
        # Tests [@ANCHOR: zero_sudo:module_secrets_crypto_key_from_store]
        self._group(False)
        self.assertIsNone(ms.crypto_key_from_store())
        with mock.patch.dict(os.environ, {"HAMS_CRYPTO_KEY": "test-env-key"}):
            self.assertEqual(self.utils._get_crypto_secret(), "test-env-key")
            self.assertEqual(redis_cache._raw_crypto_secret(), "test-env-key")

    def test_group_on_serves_the_store_not_the_environment(self):
        # Tests [@ANCHOR: zero_sudo:module_secrets_crypto_key_from_store]
        self._group(True)
        with mock.patch.dict(os.environ, {"HAMS_CRYPTO_KEY": "test-env-key"}):
            self.assertEqual(self.utils._get_crypto_secret(), "test-crypto-key-from-store")
            self.assertEqual(redis_cache._raw_crypto_secret(), "test-crypto-key-from-store")

    def test_group_on_with_a_missing_entry_is_an_error_not_a_fall_back(self):
        # Tests [@ANCHOR: zero_sudo:module_secrets_crypto_key_from_store]
        self._group(True)
        self.store_values.clear()
        with mock.patch.dict(os.environ, {"HAMS_CRYPTO_KEY": "test-env-key"}):
            with self.assertRaises(ss.SecretNotFound):
                self.utils._get_crypto_secret()
            with self.assertRaises(ss.SecretNotFound):
                redis_cache._raw_crypto_secret()

    def test_group_on_with_an_empty_entry_is_an_error(self):
        # Tests [@ANCHOR: zero_sudo:module_secrets_crypto_key_from_store]
        self._group(True)
        self.store_values[ms.CRYPTO_KEY_NAME] = ""
        with self.assertRaises(ss.SecretNotFound):
            ms.crypto_key_from_store()
