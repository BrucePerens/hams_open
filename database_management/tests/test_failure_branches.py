# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
"""Error and permission branches of db_stats.py and pg_config.py that no other test reached."""
from unittest.mock import MagicMock

from odoo.exceptions import AccessError, UserError
from odoo.tests.common import tagged

from odoo.addons.zero_sudo.tests.common import HamsTransactionCase

DB_STATS = "odoo.addons.database_management.models.db_stats"


@tagged("post_install", "-at_install")
class TestFailureBranches(HamsTransactionCase):
    def test_dba_actions_refuse_a_user_who_is_not_a_database_manager(self):
        # Tests [@ANCHOR: COMM_db_dba_cursor]
        # Tests [@ANCHOR: COMM_db_reset_stats]
        public = self.env.ref("base.public_user")
        with self.assertRaises(AccessError):
            self.env["database.query.stat"].with_user(public).action_reset_stats()

    def test_vacuum_with_no_named_table_does_nothing(self):
        # Tests [@ANCHOR: COMM_vacuum_analyze]
        connect = self.safe_patch(f"{DB_STATS}.db_connect")
        self.assertTrue(self.env["database.table.stat"].browse().action_vacuum_analyze())
        connect.assert_not_called()

    def test_bloat_cron_survives_a_pager_that_refuses_the_incident(self):
        # Tests [@ANCHOR: COMM_bloat_alert_synergy]
        stat = MagicMock(table_name="t", dead_percent=50.0)
        pager = MagicMock()
        pager["pager.incident"].report_incident.side_effect = UserError("no pager account")
        model = type(self.env["database.table.stat"])
        self.safe_patch_object(model, "search", return_value=[stat])
        self.safe_patch_object(model, "_pager_env", return_value=pager)
        with self.assertLogs(DB_STATS, "WARNING") as logs:
            self.env["database.table.stat"].cron_check_bloat()
        self.assertTrue(any("error reporting bloat" in line for line in logs.output))

    def test_pager_env_uses_the_pager_service_account_when_zero_sudo_is_present(self):
        # Tests [@ANCHOR: COMM_bloat_alert_pager_env]
        utils = self.env["zero_sudo.security.utils"]
        service = self.safe_patch_object(type(utils), "_get_service_env", return_value="svc-env")
        env_class = type(self.env)
        original = env_class.__contains__
        self.safe_patch_object(
            env_class, "__contains__", new=lambda env, name: name == "pager.incident" or original(env, name)
        )
        self.assertEqual(self.env["database.table.stat"]._pager_env(), "svc-env")
        service.assert_called_once_with("pager_duty.user_pager_service_internal")

    def test_install_extension_failure_is_a_user_error_with_the_steps(self):
        # Tests [@ANCHOR: COMM_db_install_extension]
        cr = MagicMock()
        cr.execute.side_effect = Exception("permission denied to create extension")
        stand_in = MagicMock(env=MagicMock(cr=cr))
        with self.assertRaisesRegex(UserError, "Installation Failed"):
            type(self.env["database.query.stat"]).action_install_extension(stand_in)

    def test_reset_stats_failure_is_a_user_error(self):
        # Tests [@ANCHOR: COMM_db_reset_stats]
        cursor = MagicMock()
        cursor.execute.side_effect = Exception("function does not exist")
        self.safe_patch(f"{DB_STATS}._dba_cursor", return_value=cursor)
        with self.assertRaisesRegex(UserError, "Could not reset statistics"):
            self.env["database.query.stat"].action_reset_stats()

    def test_can_alter_system_asks_the_per_parameter_privilege_on_pg15_and_later(self):
        # Tests [@ANCHOR: COMM_pg_optimize_wizard_can_alter_system]
        cr = MagicMock()
        stand_in = MagicMock(env=MagicMock(cr=cr))
        cr.fetchone.side_effect = [(160000,), (True,)]
        self.assertTrue(type(self.env["pg.optimize.wizard"])._can_alter_system(stand_in, "shared_buffers"))
        self.assertIn("has_parameter_privilege", cr.execute.call_args_list[1].args[0])

    def test_can_alter_system_asks_for_superuser_before_pg15(self):
        # Tests [@ANCHOR: COMM_pg_optimize_wizard_can_alter_system]
        cr = MagicMock()
        stand_in = MagicMock(env=MagicMock(cr=cr))
        cr.fetchone.side_effect = [(140000,), (False,)]
        self.assertFalse(type(self.env["pg.optimize.wizard"])._can_alter_system(stand_in, "shared_buffers"))
        self.assertIn("rolsuper", cr.execute.call_args_list[1].args[0])

    def test_can_reload_reads_the_function_privilege(self):
        # Tests [@ANCHOR: COMM_pg_optimize_wizard_can_reload]
        cr = MagicMock()
        stand_in = MagicMock(env=MagicMock(cr=cr))
        cr.fetchone.return_value = (True,)
        self.assertTrue(type(self.env["pg.optimize.wizard"])._can_reload(stand_in))
        self.assertIn("pg_reload_conf", cr.execute.call_args.args[0])
