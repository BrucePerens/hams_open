import os
from unittest.mock import MagicMock, patch
# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
from odoo.tests.common import tagged
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase
# from unittest.mock import MagicMock, PropertyMock
from odoo.exceptions import UserError
import subprocess
import odoo
import logging

_logger = logging.getLogger(__name__)
@tagged("post_install", "-at_install")
class TestDatabaseManagement(HamsTransactionCase):
    # Tests [@ANCHOR: database_management_db_stats_database_index_advisor]
    # Tests [@ANCHOR: database_management_db_stats_database_index_stat]
    # Tests [@ANCHOR: database_management_db_stats_database_table_stat]
    def test_01_vacuum_analyze(self):
        # Tests [@ANCHOR: COMM_vacuum_analyze]

        # Tests [@ANCHOR: COMM_db_table_stat_get_executable]
        mock_run = self.safe_patch("subprocess.run")
        self.safe_patch("shutil.which", return_value="/bin/mock")
        mock_res = MagicMock()
        mock_res.returncode = 0
        mock_run.return_value = mock_res

        stat = self.env["database.table.stat"].search(
            [("table_name", "=", "res_users")], limit=1
        )
        msg_table = "[!] DIAGNOSTIC FOR AI: res_users table must exist in database.table.stat view."
        self.assertTrue(
            stat,
            msg_table,
        )
        if stat:
            stat.action_vacuum_analyze()
            mock_run.assert_called()

    def test_01b_table_stat_id_is_the_table_oid_so_it_survives_between_reads(self):
        # Tests [@ANCHOR: COMM_db_table_stat_init]
        # A row's id must name its table. A positional row_number() shifts whenever a table is
        # created or dropped between listing the rows and clicking "Vacuum", so the action ran on
        # whichever table then held that position.
        stat = self.env["database.table.stat"].search([("table_name", "=", "res_users")], limit=1)
        self.env.cr.execute("SELECT 'public.res_users'::regclass::oid")
        self.assertEqual(stat.id, self.env.cr.fetchone()[0])

    def test_01a_vacuum_uses_the_local_socket_and_never_a_password(self):
        # Tests [@ANCHOR: COMM_vacuum_analyze]
        mock_run = self.safe_patch("subprocess.run")
        self.safe_patch("shutil.which", return_value="/bin/mock")
        mock_run.return_value = MagicMock(returncode=0)
        stat = self.env["database.table.stat"].search([("table_name", "=", "res_users")], limit=1)
        self.assertTrue(stat)
        with patch.dict(os.environ, {"PGPASSWORD": "leaked", "PGHOST": ""}):
            stat.action_vacuum_analyze()
        env = mock_run.call_args.kwargs["env"]
        self.assertNotIn("PGPASSWORD", env)
        self.assertNotIn("PGHOST", env, "no PGHOST means libpq uses the local socket")
        with patch.dict(os.environ, {"PGHOST": "/var/run/postgresql"}):
            stat.action_vacuum_analyze()
        self.assertEqual(mock_run.call_args.kwargs["env"]["PGHOST"], "/var/run/postgresql")

    def test_01b_vacuum_analyze_failures(self):
        mock_run = self.safe_patch("subprocess.run")
        mock_which = self.safe_patch("shutil.which")
        stat = self.env["database.table.stat"].search(
            [("table_name", "=", "res_users")], limit=1
        )
        if not stat:
            return

        # 1. Missing Binary
        mock_which.return_value = None
        msg_missing = "[!] DIAGNOSTIC FOR AI: action_vacuum_analyze should raise UserError if binary is missing."
        with self.assertRaises(
            UserError,
            msg=msg_missing,
        ):
            stat.action_vacuum_analyze()

        # 2. Non-Zero Exit Code
        mock_which.return_value = "/bin/mock"
        mock_res = MagicMock()
        mock_res.returncode = 1
        mock_res.stderr = "Permission denied"
        mock_run.return_value = mock_res
        msg_fail = "[!] DIAGNOSTIC FOR AI: action_vacuum_analyze should raise UserError if vacuumdb fails."
        with self.assertRaises(UserError, msg=msg_fail):
            stat.action_vacuum_analyze()

        # 3. Timeout
        mock_run.side_effect = subprocess.TimeoutExpired(cmd="vacuumdb", timeout=600)
        msg_timeout = "[!] DIAGNOSTIC FOR AI: action_vacuum_analyze should raise UserError on timeout."
        with self.assertRaises(UserError, msg=msg_timeout):
            stat.action_vacuum_analyze()

    def test_02_bloat_cron(self):
        # Tests [@ANCHOR: COMM_test_dba_cron]
        mock_env = MagicMock()
        with self.safe_patch("odoo.addons.zero_sudo.models.security_utils.ZeroSudoSecurityUtils._get_service_env", return_value=mock_env):
            cron = self.env.ref("database_management.cron_check_bloat")
            Trigger = self.env["ir.cron.trigger"].with_user(self.env.ref("base.user_root"))
            before = Trigger.search_count([("cron_id", "=", cron.id)])
            cron._trigger()
            self.assertEqual(
                Trigger.search_count([("cron_id", "=", cron.id)]), before + 1,
                "triggering the bloat cron must schedule one run",
            )
            
    def test_02b_bloat_alert_synergy(self):
        # Tests [@ANCHOR: COMM_bloat_alert_synergy]
        mock_env = MagicMock()
        mock_stat = MagicMock()
        mock_stat.table_name = "test_table"
        mock_stat.bloat_ratio = 50.0
        mock_stat.dead_percent = 50.0
        
        with self.safe_patch_object(type(self.env["database.table.stat"]), "search", return_value=[mock_stat]):
            with self.safe_patch_object(type(self.env["zero_sudo.security.utils"]), "_get_service_env", return_value=mock_env):
                self.env["database.table.stat"].cron_check_bloat()
        mock_env["pager.incident"].report_incident.assert_called()

    def test_02c_bloat_without_a_pager_module_is_logged_not_reported(self):
        # Tests [@ANCHOR: COMM_bloat_alert_pager_env]
        # Tests [@ANCHOR: COMM_bloat_alert_synergy]
        # The alert needs no pager_duty module: with none installed the cron logs the warning and carries on.
        stat = MagicMock(table_name="test_table", dead_percent=50.0)
        self.safe_patch_object(type(self.env["database.table.stat"]), "search", return_value=[stat])
        self.safe_patch_object(type(self.env["database.table.stat"]), "_pager_env", return_value=None)
        with self.assertLogs("odoo.addons.database_management.models.db_stats", "WARNING") as logs:
            self.env["database.table.stat"].cron_check_bloat()
        self.assertIn("test_table (50.0%)", logs.output[0])

    def test_02d_pager_env_is_none_when_no_incident_model_exists(self):
        # Tests [@ANCHOR: COMM_bloat_alert_pager_env]
        # Tests [@ANCHOR: COMM_bloat_alert_synergy]
        env_class = type(self.env)
        original = env_class.__contains__
        self.safe_patch_object(
            env_class, "__contains__", new=lambda env, name: name != "pager.incident" and original(env, name)
        )
        self.assertIsNone(self.env["database.table.stat"]._pager_env())

    def test_03_db_index_stats(self):
        # Tests [@ANCHOR: COMM_db_index_stats]
        mock_search = self.safe_patch_object(
            type(self.env["database.table.stat"]), "search"
        )
        mock_search.return_value = self.env["database.table.stat"].browse()
        self.env["database.table.stat"].cron_check_bloat()
        mock_search.assert_called_once()

    # Tests [@ANCHOR: database_management_db_stats_database_activity]
    def test_03_terminate_backend(self):
        # Tests [@ANCHOR: COMM_db_terminate_backend]
        self.env.cr.execute("SELECT pg_terminate_backend(999999)")
        self.assertFalse(self.env.cr.fetchone()[0])
        
        act = self.env["database.activity"].search([], limit=1)
        if act:
            mock_svc_env = MagicMock()
            with self.safe_patch_object(type(self.env["zero_sudo.security.utils"]), "_get_service_env", return_value=mock_svc_env):
                act.action_terminate_backend()
                mock_svc_env.cr.execute.assert_called()
        self.assertIn("database.activity", self.env)

    # Tests [@ANCHOR: database_management_db_stats_pg_explain_wizard]
    # Tests [@ANCHOR: database_management_db_stats_database_replication_stat]
    # Tests [@ANCHOR: database_management_db_stats_database_query_stat]
    def test_04_views(self):
        # Tests [@ANCHOR: COMM_test_dba_view]

        # Tests [@ANCHOR: COMM_db_table_stat_init]
        v1 = self.env["database.table.stat"].get_view(view_type="list")
        self.assertIn("table_name", v1["arch"])

        # Tests [@ANCHOR: COMM_db_slow_queries]

        # Tests [@ANCHOR: COMM_db_query_stat_init]
        v2 = self.env["database.query.stat"].get_view(view_type="list")
        self.assertIn("query", v2["arch"])

        # Tests [@ANCHOR: COMM_db_active_sessions]

        # Tests [@ANCHOR: COMM_db_activity_init]
        v3 = self.env["database.activity"].get_view(view_type="list")
        self.assertIn("pid", v3["arch"])

        # Tests [@ANCHOR: COMM_db_index_stats]

        # Tests [@ANCHOR: COMM_db_index_stat_init]
        v4 = self.env["database.index.stat"].get_view(view_type="list")
        self.assertIn("index_name", v4["arch"])

        # Tests [@ANCHOR: COMM_db_replication_stats]

        # Tests [@ANCHOR: COMM_db_replication_stat_init]
        v5 = self.env["database.replication.stat"].get_view(view_type="list")
        self.assertIn("usename", v5["arch"])

        # Tests [@ANCHOR: COMM_db_index_advisor]

        # Tests [@ANCHOR: COMM_db_index_advisor_init]
        v6 = self.env["database.index.advisor"].get_view(view_type="list")
        self.assertIn("table_name", v6["arch"])

        v7 = self.env["pg.explain.wizard"].get_view(view_type="form")
        self.assertIn("query", v7["arch"])

    def test_05_action_install_extension_happy_path(self):
        # Tests [@ANCHOR: COMM_db_install_extension]
        # action_install_extension had zero real test coverage -- the only anchor comment
        # referencing it (# Tested by [@ANCHOR: db_slow_queries]) turned out to point at
        # test_06_query_stats_ops below, which tests action_reset_stats(), a different method
        # entirely. pg_stat_statements is already relied upon by test_07_explain_query_security,
        # so CREATE EXTENSION IF NOT EXISTS here is a real, idempotent no-op against this test
        # environment's own Postgres, not something that needs mocking.
        result = self.env["database.query.stat"].action_install_extension()
        self.assertEqual(result["type"], "ir.actions.client")
        self.assertEqual(result["tag"], "display_notification")
        self.assertEqual(result["params"]["type"], "success")

    def test_06_query_stats_ops(self):
        # Tests [@ANCHOR: COMM_db_slow_queries]

        # Tests [@ANCHOR: COMM_db_reset_stats]
        model = self.env["database.query.stat"]

        mock_cr = MagicMock()
        mock_env = MagicMock(cr=mock_cr)

        with self.safe_patch(
            "odoo.addons.zero_sudo.models.security_utils.ZeroSudoSecurityUtils._get_service_env",
            return_value=mock_env,
        ):
            model.action_reset_stats()

        mock_cr.execute.assert_any_call("SELECT pg_stat_statements_reset()")

    def test_07_explain_query_security(self):
        # Tests [@ANCHOR: COMM_db_explain_query]
        # Generate a non-SELECT query so it appears in pg_stat_statements
        try:
            self.env.cr.execute("DELETE FROM res_users WHERE 1=0")
        except (KeyError, ValueError):
            _logger.warning("Query failed")

        stat = self.env["database.query.stat"].search([("query", "=like", "DELETE FROM res_users%")], limit=1)
        if not stat:
            # Fallback if pg_stat_statements is not capturing or test is isolated
            return
            
        msg_only_select = "Only SELECT queries can be analyzed via Explain."
        with self.assertRaises(UserError, msg=msg_only_select):
            stat.action_explain_query()

    def test_07b_explain_wizard_close(self):
        # Tests [@ANCHOR: COMM_pg_explain_wizard_close]
        wizard = self.env["pg.explain.wizard"].create(
            {"query": "SELECT 1", "explain_plan": "dummy plan"}
        )
        result = wizard.action_close()
        self.assertEqual(result, {"type": "ir.actions.act_window_close"})

    def test_08_doc_injection(self):
        # Tests [@ANCHOR: COMM_db_doc_injection]
        file_path = odoo.tools.file_open("database_management/data/documentation.html")
        self.assertTrue(file_path, "Documentation file must exist")
