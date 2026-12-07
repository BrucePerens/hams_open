# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
"""Renaming a registry row keeps its key findable: rotation and unregister look keys up by `<name>_key`."""
import os

from odoo.tests import tagged
from odoo.addons.zero_sudo.tests.real_transaction import RealTransactionCase

SCRATCH_KEY_FILE = "/opt/hams/etc/keys/rename_test.env"


@tagged("post_install", "-at_install")
class TestRegistryRename(RealTransactionCase):
    def setUp(self):
        super().setUp()
        self.addCleanup(self._remove_scratch_key_file)
        self._remove_scratch_key_file()
        self.manager = self.env.ref("daemon_key_manager.user_daemon_key_manager_service")
        self.service_user = self.env["res.users"].create(
            {"name": "Rename Test Service", "login": "rename_test_service", "is_service_account": True}
        )
        self.registry_model = self.env["daemon.key.registry"].with_user(self.manager)
        self.registry_model.register_daemon("Rename Old", self.service_user.login, SCRATCH_KEY_FILE)

    def _remove_scratch_key_file(self):
        if os.path.lexists(SCRATCH_KEY_FILE):
            os.remove(SCRATCH_KEY_FILE)

    def _key_names(self):
        self.env.cr.execute(
            "SELECT name FROM res_users_apikeys WHERE user_id = %s ORDER BY name", (self.service_user.id,)
        )
        return [row[0] for row in self.env.cr.fetchall()]

    def test_rotation_after_a_rename_revokes_the_existing_key(self):
        # Tests [@ANCHOR: daemon_key_manager:registry_rename_keeps_keys]
        registry = self.registry_model.search([("name", "=", "Rename Old")])
        self.assertEqual(self._key_names(), ["Rename Old_key"])

        registry.write({"name": "Rename New"})
        registry._rotate_key_and_write_file()

        self.assertEqual(self._key_names(), ["Rename New_key"], "the old key must be revoked, not left valid")
