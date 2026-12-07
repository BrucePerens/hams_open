# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
"""Rotation revokes every old key of the daemon, not only the first 100 or 1000."""
import os

from odoo.tests import tagged
from odoo.addons.zero_sudo.tests.real_transaction import RealTransactionCase


@tagged("post_install", "-at_install")
class TestRevokeAllOldKeys(RealTransactionCase):
    def setUp(self):
        super().setUp()
        self.paths = [f"/opt/hams/etc/keys/followup_{n}.env" for n in ("a", "b", "c")]
        self._remove_files()
        self.manager_user = self.env.ref("daemon_key_manager.user_daemon_key_manager_service")
        self.registry_model = self.env["daemon.key.registry"].with_user(self.manager_user.id)
        self.users = [
            self.env["res.users"].create(
                {"name": f"Followup {n}", "login": f"followup_svc_{n}", "is_service_account": True}
            )
            for n in ("a", "b", "c")
        ]

    def tearDown(self):
        self.env.cr.commit()
        self.registry_model.search([("user_id", "in", [u.id for u in self.users])]).unlink()
        for user in self.users:
            user.unlink()
        self.env.cr.commit()
        self._remove_files()
        super().tearDown()

    def _remove_files(self):
        for path in self.paths:
            if os.path.lexists(path):
                os.remove(path)

    def _add_old_keys(self, user, key_name, count):
        """`count` extra live keys of the account under `key_name`, copied from its newest one."""
        self.env.cr.execute(
            "INSERT INTO res_users_apikeys (name, user_id, scope, expiration_date, key, index)"
            " SELECT name, user_id, scope, expiration_date, key, index FROM res_users_apikeys,"
            " generate_series(1, %s) WHERE user_id = %s AND name = %s LIMIT %s",
            (count, user.id, key_name, count),
        )

    def _key_count(self, user, key_name):
        self.env.cr.execute("SELECT count(*) FROM res_users_apikeys WHERE user_id = %s AND name = %s", (user.id, key_name))
        return self.env.cr.fetchone()[0]

    def _key_ids(self, user):
        self.env.cr.execute("SELECT id FROM res_users_apikeys WHERE user_id = %s", (user.id,))
        return sorted(row[0] for row in self.env.cr.fetchall())

    def test_force_provision_revokes_every_old_key_beyond_the_batch_limit(self):
        # Tests [@ANCHOR: COMM_force_provision_logic]
        self.registry_model.create({"name": "Followup a", "user_id": self.users[0].id, "env_file_path": self.paths[0]})
        self.registry_model.action_force_provision_all()
        self._add_old_keys(self.users[0], "Followup a_key", 1100)
        self.assertGreater(self._key_count(self.users[0], "Followup a_key"), 1000)

        self.registry_model.action_force_provision_all()

        self.assertEqual(self._key_count(self.users[0], "Followup a_key"), 1)

    def test_single_rotation_revokes_every_old_key_beyond_the_limit(self):
        # Tests [@ANCHOR: COMM_revoke_old_keys_logic]
        registry = self.registry_model.create(
            {"name": "Followup a", "user_id": self.users[0].id, "env_file_path": self.paths[0]}
        )
        registry.action_rotate_key()
        self._add_old_keys(self.users[0], "Followup a_key", 150)
        self.assertGreater(self._key_count(self.users[0], "Followup a_key"), 100)

        registry.action_rotate_key()

        self.assertEqual(self._key_count(self.users[0], "Followup a_key"), 1)

