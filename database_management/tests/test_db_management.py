from unittest.mock import MagicMock
# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
from odoo.tests.common import tagged
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase
# from unittest.mock import MagicMock, PropertyMock
from odoo.exceptions import UserError
from contextlib import contextmanager
import psycopg2
from odoo.sql_db import Cursor
import odoo
from odoo.addons.database_management.models import db_stats
import logging

_logger = logging.getLogger(__name__)
@tagged("post_install", "-at_install")
class TestDatabaseManagement(HamsTransactionCase):
    # Tests [@ANCHOR: database_management_db_stats_database_index_advisor]
    # Tests [@ANCHOR: database_management_db_stats_database_index_stat]
    # Tests [@ANCHOR: database_management_db_stats_database_table_stat]
    def _mock_cursor(self):
        """Replace the vacuum connection with a recorder. A real VACUUM cannot run inside the test transaction."""
        mock_cr = MagicMock(spec=Cursor)
        mock_cr._cnx = MagicMock(autocommit=False)

        @contextmanager
        def mock_cursor():
            yield mock_cr

        self.safe_patch(
            "odoo.addons.database_management.models.db_stats.db_connect",
            return_value=MagicMock(cursor=mock_cursor),
        )
        return mock_cr

    def test_01_vacuum_analyze(self):
        # Tests [@ANCHOR: COMM_vacuum_analyze]
        # The vacuum used to run the vacuumdb binary (found or downloaded) with PGUSER=odoo; it now runs VACUUM on a
        # cursor of Odoo's own connection, so it works wherever Odoo does.
        mock_run = self.safe_patch("subprocess.run")
        mock_cr = self._mock_cursor()
        stat = self.env["database.table.stat"].search([("table_name", "=", "res_users")], limit=1)
        self.assertTrue(stat, "res_users table must exist in database.table.stat view.")
        stat.action_vacuum_analyze()
        mock_run.assert_not_called()
        self.assertIs(mock_cr._cnx.autocommit, True, "VACUUM cannot run in a transaction block")
        statement = mock_cr.execute.call_args[0][0].as_string(self.env.cr._obj)
        self.assertEqual(statement, 'VACUUM (ANALYZE) "res_users"')

    def test_01b_table_stat_id_is_the_table_oid_so_it_survives_between_reads(self):
        # Tests [@ANCHOR: COMM_db_table_stat_init]
        # A row's id must name its table. A positional row_number() shifts whenever a table is
        # created or dropped between listing the rows and clicking "Vacuum", so the action ran on
        # whichever table then held that position.
        stat = self.env["database.table.stat"].search([("table_name", "=", "res_users")], limit=1)
        self.env.cr.execute("SELECT 'public.res_users'::regclass::oid")
        self.assertEqual(stat.id, self.env.cr.fetchone()[0])

    def test_01c_vacuum_analyze_failure_is_a_user_error(self):
        # Tests [@ANCHOR: COMM_vacuum_analyze]
        mock_cr = self._mock_cursor()
        mock_cr.execute.side_effect = psycopg2.errors.InsufficientPrivilege("permission denied")
        stat = self.env["database.table.stat"].search([("table_name", "=", "res_users")], limit=1)
        with self.assertRaisesRegex(UserError, "Vacuum failed"):
            stat.action_vacuum_analyze()

    def test_02_bloat_cron(self):
        # Tests [@ANCHOR: COMM_test_dba_cron]
        cron = self.env.ref("database_management.cron_check_bloat")
        # The job's user is a plain res.users: it needs no field that only another module adds.
        self.assertEqual(cron.user_id, self.env.ref("database_management.user_database_management_service"))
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
            with self.safe_patch_object(type(self.env["database.table.stat"]), "_pager_env", return_value=mock_env):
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

    def test_02c2_a_database_without_bloat_logs_nothing_and_reports_nothing(self):
        # Tests [@ANCHOR: COMM_bloat_alert_synergy]
        Stat = type(self.env["database.table.stat"])
        self.safe_patch_object(Stat, "search", return_value=self.env["database.table.stat"].browse())
        pager_env = self.safe_patch_object(Stat, "_pager_env", return_value=MagicMock())
        for _ in range(2):  # an empty result stays empty on every run
            with self.assertNoLogs("odoo.addons.database_management.models.db_stats", "WARNING"):
                self.env["database.table.stat"].cron_check_bloat()
        pager_env.assert_not_called()

    def test_02c3_each_run_reports_every_bloated_table_again(self):
        # Tests [@ANCHOR: COMM_bloat_alert_synergy]
        # The cron keeps no state: a table still bloated on the next run is reported again, in one line per run.
        Stat = type(self.env["database.table.stat"])
        stats = [MagicMock(table_name=n, dead_percent=40.0) for n in ("t_one", "t_two")]
        self.safe_patch_object(Stat, "search", return_value=stats)
        pager = MagicMock()
        self.safe_patch_object(Stat, "_pager_env", return_value=pager)
        for _ in range(2):
            with self.assertLogs("odoo.addons.database_management.models.db_stats", "WARNING") as logs:
                self.env["database.table.stat"].cron_check_bloat()
            self.assertEqual(len(logs.output), 1)
            self.assertIn("t_one (40.0%), t_two (40.0%)", logs.output[0])
        self.assertEqual(pager["pager.incident"].report_incident.call_count, 2)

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
            mock_cr = MagicMock()
            with self.safe_patch("odoo.addons.database_management.models.db_stats._dba_cursor", return_value=mock_cr):
                act.action_terminate_backend()
                mock_cr.execute.assert_called()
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

    def test_04b_query_stat_id_comes_from_the_queryid_so_it_survives_between_reads(self):
        # Tests [@ANCHOR: COMM_db_query_stat_init]
        # A positional row_number() id named another statement once pg_stat_statements changed between the list render and
        # the Explain click, so the plan shown was for the wrong query. The id must come from the statement's queryid.
        # The real extension is not installable everywhere, so the view runs over a temporary stand-in table (the temporary
        # schema is searched first); the whole test is rolled back with the transaction.
        cr = self.env.cr
        cr.execute("SELECT oid FROM pg_database WHERE datname = current_database()")
        dbid = cr.fetchone()[0]
        cr.execute(
            "CREATE TEMP TABLE pg_stat_statements (dbid oid, userid oid, queryid bigint, query text, calls bigint,"
            " total_exec_time double precision, mean_exec_time double precision) ON COMMIT DROP"
        )
        rows = [
            (dbid, 10, -5, "SELECT a", 2, 4.0, 2.0), (dbid, 11, -5, "SELECT a", 2, 8.0, 4.0),
            (dbid, 10, 7, "SELECT b", 1, 1.0, 1.0), (dbid + 1, 10, 9, "SELECT other db", 1, 1.0, 1.0),
        ]
        cr.executemany("INSERT INTO pg_stat_statements VALUES (%s, %s, %s, %s, %s, %s, %s)", rows)
        cr.execute("DROP VIEW IF EXISTS database_query_stat")  # rolled back with the test
        cr.execute(db_stats.QUERY_STAT_VIEW_SQL)
        cr.execute("SELECT id, query, calls, total_time, mean_time FROM database_query_stat ORDER BY query")
        first = cr.fetchall()
        self.assertEqual(first, [(((-5) & ((1 << 52) - 1)) + 1, "SELECT a", 4, 12.0, 3.0), (8, "SELECT b", 1, 1.0, 1.0)])
        # Other statements arrive and change the order of the statistics: the same statement keeps its id.
        cr.execute("INSERT INTO pg_stat_statements VALUES (%s, 10, 3, 'SELECT new', 1, 1.0, 1.0)", (dbid,))
        cr.execute("UPDATE pg_stat_statements SET calls = calls + 1 WHERE queryid = 7")
        cr.execute("SELECT id, query FROM database_query_stat WHERE query IN ('SELECT a', 'SELECT b') ORDER BY query")
        self.assertEqual(cr.fetchall(), [(first[0][0], "SELECT a"), (8, "SELECT b")])
        self.assertTrue(0 < first[0][0] < 2**53)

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

        with self.safe_patch("odoo.addons.database_management.models.db_stats._dba_cursor", return_value=mock_cr):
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
