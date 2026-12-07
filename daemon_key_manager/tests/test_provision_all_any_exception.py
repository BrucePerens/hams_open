# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
"""force_provision_all attempts every registry whatever one of them raises."""
import os

from odoo.tests import tagged
from odoo.addons.zero_sudo.tests.real_transaction import RealTransactionCase


@tagged("post_install", "-at_install")
class TestProvisionAllAnyException(RealTransactionCase):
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

    def test_any_exception_in_one_registry_still_attempts_the_rest(self):
        # Tests [@ANCHOR: COMM_force_provision_error_handling]
        for n, user, path in zip("ab", self.users, self.paths):
            self.registry_model.create({"name": f"Followup {n}", "user_id": user.id, "env_file_path": path})
        real_rotate = type(self.registry_model)._rotate_key_and_write_file

        def _rotate(reg, *args, **kwargs):
            if reg.name == "Followup a":
                raise RuntimeError("simulated unexpected failure")
            return real_rotate(reg, *args, **kwargs)

        self.safe_patch_object(type(self.registry_model), "_rotate_key_and_write_file", _rotate)
        result = self.registry_model.action_force_provision_all()  # must not raise

        self.assertEqual(result["params"]["type"], "danger")
        self.assertIn("Followup a", result["params"]["message"].split("FAILED for:")[1])
        self.assertTrue(os.path.exists(self.paths[1]), "the registry after the failing one was still provisioned")

