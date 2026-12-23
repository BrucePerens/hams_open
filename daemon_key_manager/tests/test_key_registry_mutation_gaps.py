# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
"""Tests added to kill the mutants a mutation audit (2026-12-23) left alive in the key registry: who may register a daemon,
the revocation log's `source`, key lifetime boundaries and rotation age, what the cron and a batch rotation may touch, and
the two-phase remote rotation's bookkeeping. Real registry rows, real API keys, real key files under scratch names."""
import datetime
import os

from odoo import SUPERUSER_ID, fields
from odoo.exceptions import AccessError, ValidationError
from odoo.tests import tagged

from odoo.addons.zero_sudo.tests.real_transaction import RealTransactionCase

KEY_DIR = "/opt/hams/etc/keys/"


@tagged("post_install", "-at_install")
class TestKeyRegistryMutationGaps(RealTransactionCase):
    def setUp(self):
        super().setUp()
        self.manager = self.env.ref("daemon_key_manager.user_daemon_key_manager_service")
        self.model = self.env["daemon.key.registry"].with_user(self.manager.id)
        self.paths = []
        self.service = self.env["res.users"].create(
            {"name": "Gap Service", "login": "gap_service", "is_service_account": True}
        )
        self.other_service = self.env["res.users"].create(
            {"name": "Gap Other Service", "login": "gap_other_service", "is_service_account": True}
        )
        self.env.cr.commit()
        self.addCleanup(self._cleanup)

    def _cleanup(self):
        self.env.cr.rollback()
        self.env.invalidate_all()
        self.model.search([("user_id", "in", (self.service | self.other_service).ids)]).unlink()
        (self.service | self.other_service).unlink()
        for path in self.paths:
            if os.path.lexists(path):
                os.remove(path)
        self.env.cr.commit()

    def _path(self, name):
        path = f"{KEY_DIR}gap_{name}.env"
        self.paths.append(path)
        return path

    def _keys(self, user, name):
        self.env.cr.execute("SELECT id FROM res_users_apikeys WHERE user_id = %s AND name = %s", (user.id, name))
        return [row[0] for row in self.env.cr.fetchall()]

    def _remote(self, name, days=0):
        registry = self.model.create(
            {"name": name, "user_id": self.service.id, "env_file_path": self._path(name.lower().replace(" ", "_"))}
        )
        registry._rotate_key_and_write_file()
        registry.write({"remote_self_rotation": True, "key_lifetime_days": days})
        self.env.cr.commit()
        return registry

    def test_an_administrator_may_register_a_daemon(self):
        # Tests [@ANCHOR: COMM_register_daemon_api]
        admin = self.env.ref("base.user_admin")
        path = self._path("admin_register")
        self.assertTrue(
            self.env["daemon.key.registry"].with_user(admin.id).register_daemon("Gap Admin Register", self.service.login, path)
        )
        self.assertTrue(os.path.exists(path))

    def test_an_ordinary_user_cannot_unregister_a_daemon(self):
        # Tests [@ANCHOR: daemon_key_manager:unregister_daemon]
        regular = self.env["res.users"].create({"name": "Gap Regular", "login": "gap_regular"})
        self.addCleanup(lambda: (regular.unlink(), self.env.cr.commit()))
        self.model.register_daemon("Gap Unregister", self.service.login, self._path("unregister"))
        with self.assertRaises(AccessError):
            self.env["daemon.key.registry"].with_user(regular.id).unregister_daemon("Gap Unregister")
        self.assertEqual(len(self.model.search([("name", "=", "Gap Unregister")])), 1)

    def _provisioned(self, name, user):
        registry = self.model.create({"name": name, "user_id": user.id, "env_file_path": self._path(name.lower().replace(" ", "_"))})
        registry._rotate_key_and_write_file()
        self.env.cr.commit()
        return registry, self._keys(user, f"{name}_key")[0]

    # Tests [@ANCHOR: daemon_key_manager:apikey_revocation_log_hook]
    def test_the_revocation_log_names_who_revoked_the_key(self):
        keys = self.env["res.users.apikeys"]
        log = self.env["apikey.revocation.log"].with_user(self.manager.id)
        for index, (actor, source) in enumerate(
            ((self.service.id, "user"), (SUPERUSER_ID, "automatic"), (self.manager.id, "admin"))
        ):
            _registry, key_id = self._provisioned(f"Gap Log {index}", self.service)
            keys.browse(key_id).with_user(actor).sudo().unlink()
            self.env.cr.commit()
            row = log.search([("key_id", "=", key_id)])
            self.assertEqual(row.source, source, index)
            self.assertEqual(len(row.key_fingerprint), 12)

    # Tests [@ANCHOR: daemon_key_manager:registry_unlink_revokes_keys]
    def test_deleting_a_registry_revokes_its_own_key_and_no_other(self):
        mine, _mine_key = self._provisioned("Gap Alpha", self.service)
        _theirs, their_key = self._provisioned("Gap Beta", self.other_service)
        mine.unlink()
        self.env.cr.commit()
        self.assertFalse(self._keys(self.service, "Gap Alpha_key"))
        self.assertEqual(self._keys(self.other_service, "Gap Beta_key"), [their_key])

    # Tests [@ANCHOR: daemon_key_manager:lifetime_days]
    # Tests [@ANCHOR: daemon_key_manager:rotation_age_days]
    def test_key_lifetime_boundaries_and_rotation_age(self):
        for days in (90, 400):
            registry = self.model.create(
                {"name": f"Gap Life {days}", "user_id": self.service.id, "env_file_path": self._path(f"life_{days}"),
                 "remote_self_rotation": True, "key_lifetime_days": days}
            )
            self.assertEqual(registry._lifetime_days(), days)
            self.assertEqual(registry._rotation_age_days(), days - 31)
        for days in (89, 401):
            with self.assertRaises(ValidationError), self.env.cr.savepoint():
                self.model.create(
                    {"name": f"Gap Life {days}", "user_id": self.service.id, "env_file_path": self._path(f"life_{days}"),
                     "remote_self_rotation": True, "key_lifetime_days": days}
                )
        plain = self.model.create({"name": "Gap Plain", "user_id": self.service.id, "env_file_path": self._path("plain")})
        self.assertEqual((plain._lifetime_days(), plain._rotation_age_days()), (90, 59))
        with self.assertRaises(ValidationError):
            plain.key_lifetime_days = 120

    def test_a_default_lifetime_row_is_left_alone_by_apply_key_lifetime(self):
        # Tests [@ANCHOR: COMM_action_apply_key_lifetime]
        registry = self._remote("Gap Default Life", days=0)
        before = self._expiry(registry)
        self.assertEqual(registry.action_apply_key_lifetime(), 0)
        self.assertEqual(self._expiry(registry), before)
        registry.write({"key_lifetime_days": 365})
        self.env.cr.commit()
        self.assertEqual(registry.action_apply_key_lifetime(), 1)
        self.assertGreater(self._expiry(registry), before + datetime.timedelta(days=200))

    def _expiry(self, registry):
        self.env.cr.execute(
            "SELECT expiration_date FROM res_users_apikeys WHERE user_id = %s AND name = %s",
            (registry.user_id.id, f"{registry.name}_key"),
        )
        return self.env.cr.fetchone()[0]

    def test_only_a_long_lifetime_grants_the_long_usage_group(self):
        long_group = self.env.ref("daemon_key_manager.group_daemon_key_usage_long")
        short = self._remote("Gap Short Group", days=90)
        short._ensure_usage_group(self.service)
        self.assertNotIn(long_group, self.service.group_ids)
        long = self._remote("Gap Long Group", days=365)
        long._ensure_usage_group(self.service)
        self.env.invalidate_all()
        self.assertIn(long_group, self.service.group_ids)

    def test_a_remote_key_not_yet_due_reports_when_it_will_be(self):
        # Tests [@ANCHOR: COMM_rotate_own_key_api]
        registry = self._remote("Gap Not Due")
        registry.last_rotated = fields.Datetime.now() - datetime.timedelta(days=30)
        self.env.cr.commit()
        last = registry.last_rotated
        answer = registry._issue_remote_rotation()
        self.assertEqual(answer["status"], "not_due")
        self.assertEqual(answer["next_rotation"], fields.Datetime.to_string(last + datetime.timedelta(days=59)))
        self.assertFalse(registry.pending_key_id)
        registry.last_rotated = fields.Datetime.now() - datetime.timedelta(days=60)
        self.assertEqual(registry._issue_remote_rotation()["status"], "issued")

    def test_confirming_a_remote_rotation_keeps_the_new_key_and_revokes_the_old(self):
        registry = self._remote("Gap Confirm")
        old_id = self._keys(self.service, "Gap Confirm_key")[0]
        registry.last_rotated = fields.Datetime.now() - datetime.timedelta(days=60)
        issued = registry._issue_remote_rotation()
        new_key = issued["key"]
        new_id = registry._own_key_row_id(new_key)
        self.assertTrue(new_id)
        self.assertNotEqual(new_id, old_id)
        self.assertEqual(registry.pending_key_id, new_id)
        registry._confirm_remote_rotation(new_key)
        self.assertEqual(self._keys(self.service, "Gap Confirm_key"), [new_id])
        self.assertEqual(registry._own_key_row_id(new_key), new_id)
        self.assertFalse(registry.pending_key_id)

    def test_a_key_with_the_right_index_but_the_wrong_secret_is_not_the_registrys(self):
        registry = self._remote("Gap Secret")
        registry.last_rotated = fields.Datetime.now() - datetime.timedelta(days=60)
        key = registry._issue_remote_rotation()["key"]
        self.assertTrue(registry._own_key_row_id(key))
        self.assertIsNone(registry._own_key_row_id(key[:8] + "x" * (len(key) - 8)))
        self.assertIsNone(registry._own_key_row_id(key[:7] + "x" * (len(key) - 7)))

    def test_a_batch_rotation_does_not_revoke_the_keys_of_other_daemons(self):
        # Tests [@ANCHOR: COMM_cron_rotation_logic]
        first = self.model.create({"name": "Gap Batch A", "user_id": self.service.id, "env_file_path": self._path("batch_a")})
        second = self.model.create(
            {"name": "Gap Batch B", "user_id": self.other_service.id, "env_file_path": self._path("batch_b")}
        )
        first._rotate_key_and_write_file()
        second._rotate_key_and_write_file()
        self.env.cr.commit()
        before = self._keys(self.other_service, "Gap Batch B_key")
        everything = self.env["res.users.apikeys"].search(
            [("user_id", "in", (self.service | self.other_service).ids), ("name", "in", ["Gap Batch A_key", "Gap Batch B_key"])]
        )
        self.assertEqual(len(everything), 2)
        first._rotate_key_and_write_file(pre_fetched_keys=everything.with_user(self.manager.id))
        self.assertEqual(self._keys(self.other_service, "Gap Batch B_key"), before)
        self.assertEqual(len(self._keys(self.service, "Gap Batch A_key")), 1)

    def test_the_cron_rotates_after_the_rotation_age_and_not_before(self):
        due = self.model.create({"name": "Gap Cron Due", "user_id": self.service.id, "env_file_path": self._path("cron_due")})
        early = self.model.create(
            {"name": "Gap Cron Early", "user_id": self.other_service.id, "env_file_path": self._path("cron_early")}
        )
        now = fields.Datetime.now()
        due.last_rotated = now - datetime.timedelta(days=60)
        early.last_rotated = now - datetime.timedelta(days=55)
        self.env.cr.commit()
        early_stamp = early.last_rotated
        self.model._cron_rotate_all_keys()
        self.env.invalidate_all()
        self.assertGreater(due.last_rotated, now - datetime.timedelta(days=1))
        self.assertEqual(early.last_rotated, early_stamp)

    def test_force_provision_reports_how_many_succeeded_and_which_failed(self):
        # Tests [@ANCHOR: COMM_force_provision_error_handling]
        good = self.model.create({"name": "Gap Prov Good", "user_id": self.service.id, "env_file_path": self._path("prov_good")})
        bad = self.model.create({"name": "Gap Prov Bad", "user_id": self.other_service.id, "env_file_path": self._path("prov_bad")})
        self.env.cr.commit()
        real = type(self.model)._rotate_key_and_write_file

        def rotate(reg, pre_fetched_keys=None):
            if reg.name == "Gap Prov Bad":
                raise OSError("not writable")
            return real(reg, pre_fetched_keys=pre_fetched_keys)

        self.safe_patch_object(type(self.model), "_rotate_key_and_write_file", rotate)
        answer = self.model.search([("id", "in", (good | bad).ids)]).action_force_provision_all()
        message = answer["params"]["message"]
        self.assertIn("FAILED for: Gap Prov Bad", message)
        self.assertRegex(message, r"Provisioned keys for \d+ daemon\(s\)")
        ok = int(message.split("Provisioned keys for ")[1].split(" ")[0])
        failed = message.split("FAILED for: ")[1].split(", ")
        total = self.model.search_count([("remote_self_rotation", "=", False), ("user_id.active", "=", True)])
        self.assertEqual(ok, total - len(failed))
