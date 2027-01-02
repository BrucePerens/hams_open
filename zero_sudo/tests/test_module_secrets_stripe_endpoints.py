# -*- coding: utf-8 -*-
# This file is part of hams_open, an open source module.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""The per-endpoint Stripe webhook secrets are served by group `stripe` like the shared one. Test values only. Story: zero_sudo/docs/stories/secret_store_tier_a.md ("Module secrets")."""

from odoo.exceptions import UserError
from odoo.tests.common import TransactionCase, tagged

from odoo.addons.zero_sudo.daemon import secret_store as ss
from odoo.addons.zero_sudo.models import module_secrets as ms
from odoo.addons.zero_sudo.models.core_secrets import MOVED_MARKER
from odoo.addons.zero_sudo.tests.common import SafePatchMixin

GROUP = "stripe"
KEYS = ("stripe.secret_key", "stripe.webhook_secret", "stripe.webhook_secret.club_dues", "stripe.webhook_secret.comm_consent", "stripe.webhook_secret.ipv6_gateway")


class _DictBackend:
    label = "test"

    def __init__(self, values):
        self.values = values

    def get(self, name):
        return self.values.get(ss.check_name(name))


@tagged("post_install", "-at_install")
class TestModuleSecretsStripeEndpoints(TransactionCase, SafePatchMixin):

    def setUp(self):
        super().setUp()
        self.icp = self.env["ir.config_parameter"]
        self.store_values = {k: "test-stripe-store-" + k for k in KEYS}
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
        self.safe_patch_object(ms, "enabled_groups", return_value=frozenset({GROUP}) if on else frozenset())

    def test_group_off_reads_the_database(self):
        # Tests [@ANCHOR: zero_sudo:module_secrets_get_param]
        self._group(False)
        self._set_row(KEYS[0], "test-stripe-database-copy")
        self.assertEqual(self.icp._get_param(KEYS[0]), "test-stripe-database-copy")

    def test_group_on_serves_the_store_and_keeps_secrets_out_of_the_database(self):
        # Tests [@ANCHOR: zero_sudo:module_secrets_get_param]
        # Tests [@ANCHOR: zero_sudo:module_secrets_db_value]
        # Tests [@ANCHOR: zero_sudo:module_secrets_clear_from_database]
        # Tests [@ANCHOR: zero_sudo:module_secrets_restore_to_database]
        for key in KEYS:
            self._set_row(key, self.store_values[key])
        self._group(True)
        self.assertEqual(ms.param_keys(), KEYS)
        for key in KEYS:
            self.assertEqual(self.icp._get_param(key), self.store_values[key])
        with self.assertRaises(UserError):
            self.icp.set_param(KEYS[0], "test-stripe-typed")
        self.assertEqual(self.icp._hams_module_secrets_clear_from_database(), sorted(KEYS))
        for key in KEYS:
            self.assertEqual(self._row(key), MOVED_MARKER)
            self.assertEqual(self.icp._get_param(key), self.store_values[key])
        self.assertEqual(self.icp._hams_module_secrets_restore_to_database(), sorted(KEYS))
        for key in KEYS:
            self.assertEqual(self._row(key), self.store_values[key])
