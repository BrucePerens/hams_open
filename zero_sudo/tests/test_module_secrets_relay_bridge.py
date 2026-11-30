# -*- coding: utf-8 -*-
# This file is part of hams_open, an open source module.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Group `relay_bridge` of hams_module_secrets_from_store: its parameters come from the secret store and the database
rows never hold the secret. Test values only. Story: zero_sudo/docs/stories/secret_store_tier_a.md ("Module secrets")."""

from odoo.exceptions import UserError
from odoo.tests.common import TransactionCase, tagged

from odoo.addons.zero_sudo.daemon import secret_store as ss
from odoo.addons.zero_sudo.models import module_secrets as ms
from odoo.addons.zero_sudo.models.core_secrets import MOVED_MARKER
from odoo.addons.zero_sudo.tests.common import SafePatchMixin

KEYS = ('ham_relay_bridge.api_key', 'ham_relay_bridge.source_publish_key', 'ham_relay_bridge.turn_secret')


class _DictBackend:
    label = "test"

    def __init__(self, values):
        self.values = values

    def get(self, name):
        return self.values.get(ss.check_name(name))


@tagged("post_install", "-at_install")
class TestModuleSecretsRelayBridge(TransactionCase, SafePatchMixin):

    def setUp(self):
        super().setUp()
        self.icp = self.env["ir.config_parameter"]
        self.store_values = {k: "test-relay_bridge-store-" + k for k in KEYS}
        self.safe_patch_object(
            ms, "module_secret_store", side_effect=lambda: ss.SecretStore([_DictBackend(self.store_values)]))

    def _set_row(self, key, value):
        self.env.cr.execute(
            "INSERT INTO ir_config_parameter (key, value) VALUES (%s, %s) "
            "ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value", [key, value])
        self.env.invalidate_all()
        self.env.registry.clear_cache("stable")

    def _row(self, key):
        self.env.flush_all()
        self.env.cr.execute("SELECT value FROM ir_config_parameter WHERE key = %s", [key])
        row = self.env.cr.fetchone()
        return row and row[0]

    def _group(self, on):
        self.safe_patch_object(ms, "enabled_groups", return_value=frozenset({"relay_bridge"}) if on else frozenset())

    def test_group_off_reads_the_database(self):
        # Tests [@ANCHOR: zero_sudo:module_secrets_get_param]
        self._group(False)
        self._set_row(KEYS[0], "test-relay_bridge-database-copy")
        self.assertEqual(self.icp._get_param(KEYS[0]), "test-relay_bridge-database-copy")

    def test_group_on_serves_the_store_and_keeps_secrets_out_of_the_database(self):
        # Tests [@ANCHOR: zero_sudo:module_secrets_get_param]
        # Tests [@ANCHOR: zero_sudo:module_secrets_db_value]
        # Tests [@ANCHOR: zero_sudo:module_secrets_clear_from_database]
        self._set_row(KEYS[0], "test-relay_bridge-database-copy")
        self._group(True)
        self.assertEqual(ms.param_keys(), KEYS)
        for key in KEYS:
            self.assertEqual(self.icp._get_param(key), "test-relay_bridge-store-" + key)
        with self.assertRaises(UserError):
            self.icp.set_param(KEYS[0], "test-relay_bridge-typed")
        self._set_row(KEYS[0], self.store_values[KEYS[0]])
        self.assertEqual(self.icp._hams_module_secrets_clear_from_database(), [KEYS[0]])
        self.assertEqual(self._row(KEYS[0]), MOVED_MARKER)
        self.env.cr.execute("SELECT key FROM ir_config_parameter WHERE value LIKE 'test-relay_bridge-%%'")
        self.assertEqual(self.env.cr.fetchall(), [])
