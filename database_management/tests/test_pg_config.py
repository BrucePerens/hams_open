# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
import psycopg2.errors
import yaml
from odoo.tests.common import tagged
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase
from odoo.exceptions import UserError
from psycopg2 import sql
from unittest.mock import MagicMock
from contextlib import contextmanager
from odoo.sql_db import Cursor


@tagged("post_install", "-at_install")
class TestPgConfig(HamsTransactionCase):

    def setUp(self):
        super().setUp()
        self.admin = self.env.ref("base.user_admin")

    def test_01_optimization_wizard(self):
        # Tests [@ANCHOR: COMM_pg_optimize_wizard_compute_settings]
        self.safe_patch(
            "odoo.addons.database_management.models.pg_config.PgOptimizeWizard._can_alter_system", return_value=True
        )
        self.safe_patch(
            "odoo.addons.database_management.models.pg_config.PgOptimizeWizard._can_reload", return_value=True
        )
        # Tests [@ANCHOR: COMM_pg_optimize_wizard]
        wizard = (
            self.env["pg.optimize.wizard"]
            .with_user(self.admin)
            .create(
                {
                    "ram_gb": 16,
                    "cpu_cores": 8,
                    "storage_type": "ssd",
                    "max_connections": 500,
                }
            )
        )
        mock_cr = MagicMock(spec=Cursor)
        mock_cr.transaction = MagicMock()
        mock_cr._cnx = MagicMock(autocommit=False)
        
        @contextmanager
        def mock_cursor():
            yield mock_cr

        self.safe_patch_object(self.env.registry, "cursor", side_effect=mock_cursor)
        res = wizard.action_apply_optimizations()
        self.assertIs(
            mock_cr._cnx.autocommit,
            True,
            "[!] DIAGNOSTIC FOR AI: ALTER SYSTEM cannot run in a transaction block; the wizard's cursor must be in autocommit mode.",
        )
        msg_client = "[!] DIAGNOSTIC FOR AI: pg.optimize.wizard.action_apply_optimizations should return a client action."
        self.assertEqual(res.get("type"), "ir.actions.client", msg_client)

        mock_execute = mock_cr.execute

        # Verify specific calculations
        # 16GB * 0.25 = 4GB = 4096MB
        # 16GB * 0.75 = 12GB = 12288MB
        # min(1024, 16GB * 0.05) = min(1024, 819) = 819MB
        # max(4, (16GB * 0.25) / 500) = max(4, 4096 / 500) = max(4, 8.19) = 8MB

        calls = [
            call[0][0]
            for call in mock_execute.call_args_list
            if isinstance(call[0][0], (sql.SQL, sql.Composed))
        ]
        query_strings = [c.as_string(self.env.cr._obj) for c in calls]

        self.assertTrue(
            any("SET \"shared_buffers\" = '4096MB'" in s for s in query_strings)
        )
        self.assertTrue(
            any("SET \"effective_cache_size\" = '12288MB'" in s for s in query_strings)
        )
        self.assertTrue(
            any("SET \"maintenance_work_mem\" = '819MB'" in s for s in query_strings)
        )
        self.assertTrue(any("SET \"work_mem\" = '8MB'" in s for s in query_strings))
        self.assertTrue(
            any("SET \"max_connections\" = '500'" in s for s in query_strings)
        )
        self.assertTrue(
            any("SET \"random_page_cost\" = '1.1'" in s for s in query_strings)
        )

    def _optimize_wizard(self):
        return self.env["pg.optimize.wizard"].with_user(self.admin).create(
            {"ram_gb": 16, "cpu_cores": 8, "storage_type": "ssd", "max_connections": 500}
        )

    def test_01c_optimization_wizard_without_rights_shows_the_sql(self):
        # Tests [@ANCHOR: COMM_pg_optimize_wizard_can_reload]
        # Tests [@ANCHOR: COMM_pg_optimize_wizard_can_alter_system]
        # Tests [@ANCHOR: COMM_pg_optimize_wizard_compute_settings]
        # Tests [@ANCHOR: COMM_pg_optimize_wizard]
        # G09: for an Odoo role that may not ALTER SYSTEM (the normal case) the wizard used to die with a database error.
        self.safe_patch(
            "odoo.addons.database_management.models.pg_config.PgOptimizeWizard._can_alter_system", return_value=False
        )
        self.safe_patch(
            "odoo.addons.database_management.models.pg_config.PgOptimizeWizard._can_reload", return_value=False
        )
        opened = self.safe_patch_object(self.env.registry, "cursor")
        wizard = self._optimize_wizard()
        res = wizard.action_apply_optimizations()
        opened.assert_not_called()
        self.assertEqual(res["type"], "ir.actions.act_window")
        self.assertEqual(wizard.state, "manual")
        self.assertIn("ALTER SYSTEM SET shared_buffers = '4096MB';", wizard.manual_sql)
        self.assertIn("ALTER SYSTEM SET max_connections = '500';", wizard.manual_sql)
        self.assertIn("SELECT pg_reload_conf();", wizard.manual_sql)
        self.assertIn("work_mem = '8MB'", wizard.manual_conf)
        self.assertNotIn("ALTER", wizard.manual_conf)

    def test_01d_optimization_wizard_applies_what_the_role_may_and_shows_the_rest(self):
        # Tests [@ANCHOR: COMM_pg_optimize_wizard_can_reload]
        # Tests [@ANCHOR: COMM_pg_optimize_wizard_can_alter_system]
        # Tests [@ANCHOR: COMM_pg_optimize_wizard]
        # PostgreSQL 15 grants ALTER SYSTEM per parameter, so a role can be allowed some settings and not others.
        self.safe_patch(
            "odoo.addons.database_management.models.pg_config.PgOptimizeWizard._can_alter_system",
            side_effect=lambda param: param == "work_mem",
        )
        self.safe_patch(
            "odoo.addons.database_management.models.pg_config.PgOptimizeWizard._can_reload", return_value=True
        )
        mock_cr = MagicMock(spec=Cursor)
        mock_cr._cnx = MagicMock(autocommit=False)

        @contextmanager
        def mock_cursor():
            yield mock_cr

        self.safe_patch_object(self.env.registry, "cursor", side_effect=mock_cursor)
        wizard = self._optimize_wizard()
        wizard.action_apply_optimizations()
        applied = [c[0][0].as_string(self.env.cr._obj) for c in mock_cr.execute.call_args_list if not isinstance(c[0][0], str)]
        self.assertEqual(len(applied), 1)
        self.assertIn("work_mem", applied[0])
        self.assertNotIn("SET work_mem", wizard.manual_sql)
        self.assertIn("shared_buffers", wizard.manual_sql)
        self.assertNotIn("pg_reload_conf", wizard.manual_sql)

    def test_01g_optimization_wizard_names_the_setting_postgresql_refused(self):
        # Tests [@ANCHOR: COMM_pg_optimize_wizard]
        # The settings are applied one by one; a refusal part way used to surface as a raw database traceback that did
        # not say what was already in postgresql.auto.conf.
        self.safe_patch(
            "odoo.addons.database_management.models.pg_config.PgOptimizeWizard._can_alter_system", return_value=True
        )
        self.safe_patch(
            "odoo.addons.database_management.models.pg_config.PgOptimizeWizard._can_reload", return_value=True
        )
        mock_cr = MagicMock(spec=Cursor)
        mock_cr._cnx = MagicMock(autocommit=False)
        calls = []

        def execute(query, *args):
            calls.append(query)
            if len(calls) == 3:
                raise psycopg2.errors.InsufficientPrivilege("permission denied to set parameter")

        mock_cr.execute.side_effect = execute

        @contextmanager
        def mock_cursor():
            yield mock_cr

        self.safe_patch_object(self.env.registry, "cursor", side_effect=mock_cursor)
        wizard = self._optimize_wizard()
        with self.assertRaises(UserError) as caught:
            wizard.action_apply_optimizations()
        message = str(caught.exception)
        self.assertIn("permission denied to set parameter", message)
        names = [c.as_string(self.env.cr._obj) for c in calls]
        self.assertIn(names[2].split('"')[1], message, "names the setting that failed")
        self.assertIn(names[0].split('"')[1], message, "names the settings already written")

    def test_01e_optimization_wizard_reads_hardware_of_a_local_server(self):
        # Tests [@ANCHOR: COMM_pg_optimize_wizard_default_max_connections]
        # Tests [@ANCHOR: COMM_pg_optimize_wizard_hardware]
        # Tests [@ANCHOR: COMM_pg_optimize_wizard_server_is_local]
        # Tests [@ANCHOR: COMM_pg_optimize_wizard]
        self.safe_patch(
            "odoo.addons.database_management.models.pg_config.PgOptimizeWizard._server_is_local", return_value=True
        )
        self.safe_patch("odoo.addons.database_management.models.pg_config.os.cpu_count", return_value=12)
        ram_gb, cores, _note = self.env["pg.optimize.wizard"]._hardware()
        with open("/proc/meminfo") as meminfo:
            expected = max(1, round(int(meminfo.readline().split()[1]) / 1024 / 1024))
        self.assertEqual((ram_gb, cores), (expected, 12))
        wizard = self.env["pg.optimize.wizard"].with_user(self.admin).create({})
        self.assertEqual((wizard.ram_gb, wizard.cpu_cores), (expected, 12))
        self.env.cr.execute("SELECT current_setting('max_connections')::int")
        self.assertEqual(wizard.max_connections, self.env.cr.fetchone()[0])

    def test_01f_optimization_wizard_asks_for_the_hardware_of_a_remote_server(self):
        # Tests [@ANCHOR: COMM_pg_optimize_wizard_hardware]
        # Tests [@ANCHOR: COMM_pg_optimize_wizard_server_is_local]
        # Tests [@ANCHOR: COMM_pg_optimize_wizard]
        self.safe_patch(
            "odoo.addons.database_management.models.pg_config.PgOptimizeWizard._server_is_local", return_value=False
        )
        ram_gb, cores, note = self.env["pg.optimize.wizard"]._hardware()
        self.assertEqual((ram_gb, cores), (8, 4))
        self.assertIn("enter the real values", note)

    def test_02_ha_wizard(self):
        # Tests [@ANCHOR: COMM_pg_ha_wizard]
        wizard = (
            self.env["pg.ha.wizard"]
            .with_user(self.admin)
            .create(
                {
                    "primary_ip": "192.168.1.10",
                    "secondary_ip": "192.168.1.11",
                    "replication_pass": "testpass",
                }
            )
        )
        wizard.action_generate()

        msg_gen = "[!] DIAGNOSTIC FOR AI: pg.ha.wizard state should be 'generated' after generation."
        self.assertEqual(wizard.state, "generated", msg_gen)
        # Assert Patroni Primary details
        self.assertIn("192.168.1.10:8008", wizard.patroni_primary)
        self.assertIn("password: \"testpass\"", wizard.patroni_primary)
        self.assertIn("name: node1", wizard.patroni_primary)

        # Assert Patroni Secondary details
        self.assertIn("192.168.1.11:8008", wizard.patroni_secondary)
        self.assertIn("password: \"testpass\"", wizard.patroni_secondary)
        self.assertIn("name: node2", wizard.patroni_secondary)

        # Assert PgBouncer details
        self.assertIn("pool_mode = transaction", wizard.pgbouncer_ini)
        self.assertIn("listen_port = 6432", wizard.pgbouncer_ini)

    def test_01b_optimization_wizard_errors(self):
        wizard = (
            self.env["pg.optimize.wizard"]
            .with_user(self.admin)
            .create({"ram_gb": 0, "cpu_cores": 8, "max_connections": 200})
        )
        with self.assertRaises(UserError):
            wizard.action_apply_optimizations()

        wizard2 = (
            self.env["pg.optimize.wizard"]
            .with_user(self.admin)
            .create({"ram_gb": 16, "cpu_cores": 8, "max_connections": 0})
        )
        with self.assertRaises(UserError):
            wizard2.action_apply_optimizations()

    def test_02d_ha_wizard_validation_errors(self):
        # Tests [@ANCHOR: COMM_pg_ha_wizard_validate_inputs]
        # Test invalid IP
        wizard = (
            self.env["pg.ha.wizard"]
            .with_user(self.admin)
            .create({"primary_ip": "invalid-ip", "secondary_ip": "10.0.0.2"})
        )
        msg_ip = "Invalid Primary Node IP format"
        with self.assertRaisesRegex(UserError, msg_ip):
            wizard.action_generate()

        # Test short password
        wizard2 = (
            self.env["pg.ha.wizard"]
            .with_user(self.admin)
            .create(
                {
                    "primary_ip": "10.0.0.1",
                    "secondary_ip": "10.0.0.2",
                    "replication_pass": "short",
                }
            )
        )
        msg_pass = "Password must be at least 8 characters"
        with self.assertRaisesRegex(UserError, msg_pass):
            wizard2.action_generate()

    def test_02k_ha_wizard_refuses_one_address_for_both_nodes(self):
        # Tests [@ANCHOR: COMM_pg_ha_wizard_validate_inputs]
        # Two nodes on one address listen on the same ports; the generated pair could never form a cluster.
        for primary, secondary in (("10.0.0.1", "10.0.0.1"), ("192.168.5.5", "192.168.5.5")):
            wizard = self.env["pg.ha.wizard"].with_user(self.admin).create(
                {"primary_ip": primary, "secondary_ip": secondary}
            )
            with self.assertRaisesRegex(UserError, "must be different addresses"):
                wizard.action_generate()
            self.assertEqual(wizard.state, "input")

    def test_02l_ha_wizard_data_dir_is_the_one_the_administrator_enters(self):
        # Tests [@ANCHOR: COMM_pg_ha_wizard]
        # A Debian or Red Hat node does not keep its data in /var/lib/postgresql/data.
        default = self._ha_wizard_texts()
        self.assertEqual(default.data_dir, "/var/lib/postgresql/data")
        for path in ("/var/lib/postgresql/16/main", "/var/lib/pgsql/15/data", "/srv/pg-data"):
            wizard = self._ha_wizard_texts(data_dir=path)
            for text in (wizard.patroni_primary, wizard.patroni_secondary):
                self.assertEqual(yaml.safe_load(text)["postgresql"]["data_dir"], path)

    def test_02m_ha_wizard_refuses_a_data_dir_that_is_not_a_plain_absolute_path(self):
        # Tests [@ANCHOR: COMM_pg_ha_wizard_validate_inputs]
        for path in ("", "relative/dir", "/var/lib/pg data", "/var/../etc", "/var/lib/pg\nname: x", "/a#b", "/a: b"):
            with self.subTest(path=path):
                wizard = self.env["pg.ha.wizard"].with_user(self.admin).create(
                    {"primary_ip": "10.0.0.1", "secondary_ip": "10.0.0.2", "data_dir": path}
                )
                with self.assertRaisesRegex(UserError, "Invalid data directory"):
                    wizard.action_generate()

    def test_02e_ha_wizard_yaml_keeps_a_number_like_password_a_string(self):
        # Tests [@ANCHOR: COMM_pg_ha_wizard]
        # A plain `password: 00123456` is read by YAML 1.1 (Patroni uses PyYAML) as the octal integer 42798, so Patroni
        # would set a different password than the one the operator was shown. The generated YAML must give back the
        # same string for every password the wizard accepts.
        for password in ("00123456", "12345678", "0x123456", "2020-01-01", "12:34:56"):
            wizard = self.env["pg.ha.wizard"].with_user(self.admin).create(
                {"primary_ip": "10.0.0.1", "secondary_ip": "10.0.0.2", "replication_pass": password}
            )
            wizard.action_generate()
            for text in (wizard.patroni_primary, wizard.patroni_secondary):
                auth = yaml.safe_load(text)["postgresql"]["authentication"]
                self.assertEqual(auth["replication"]["password"], password)
                self.assertNotEqual(auth["superuser"]["password"], password)

    def test_02f_ha_wizard_refuses_an_ipv6_node_address(self):
        # Tests [@ANCHOR: COMM_pg_ha_wizard_validate_inputs]
        # `{ip}:8008` is not a valid address with an IPv6 literal ("fd00::1:8008" has no port); the generated files would
        # be wrong, so the wizard says so instead of producing them.
        wizard = self.env["pg.ha.wizard"].with_user(self.admin).create(
            {"primary_ip": "fd00::1", "secondary_ip": "10.0.0.2"}
        )
        with self.assertRaisesRegex(UserError, "IPv4"):
            wizard.action_generate()

    def _ha_wizard_texts(self, **values):
        vals = {"primary_ip": "10.0.0.1", "secondary_ip": "10.0.0.2", "replication_pass": "RepPass-12345"}
        vals.update(values)
        wizard = self.env["pg.ha.wizard"].with_user(self.admin).create(vals)
        wizard.action_generate()
        return wizard

    def test_02g_ha_wizard_superuser_has_its_own_password(self):
        # Tests [@ANCHOR: COMM_pg_ha_wizard]
        # G07: the superuser used to be given the replication password.
        wizard = self._ha_wizard_texts(superuser_pass="SuperPass-67890")
        for text in (wizard.patroni_primary, wizard.patroni_secondary):
            auth = yaml.safe_load(text)["postgresql"]["authentication"]
            self.assertEqual(auth["replication"]["password"], "RepPass-12345")
            self.assertEqual(auth["superuser"]["password"], "SuperPass-67890")
        other = self.env["pg.ha.wizard"].with_user(self.admin).create({})
        self.assertNotEqual(other.superuser_pass, other.replication_pass)

    def test_02h_ha_wizard_refuses_one_password_for_both_roles(self):
        # Tests [@ANCHOR: COMM_pg_ha_wizard_validate_inputs]
        wizard = self.env["pg.ha.wizard"].with_user(self.admin).create(
            {"replication_pass": "SamePass-12345", "superuser_pass": "SamePass-12345"}
        )
        with self.assertRaisesRegex(UserError, "must be different"):
            wizard.action_generate()
        weak = self.env["pg.ha.wizard"].with_user(self.admin).create({"superuser_pass": "short"})
        with self.assertRaisesRegex(UserError, "Superuser Password must be at least 8"):
            weak.action_generate()
        yamlish = self.env["pg.ha.wizard"].with_user(self.admin).create({"superuser_pass": "#startsWithHash"})
        with self.assertRaisesRegex(UserError, "Superuser Password contains characters"):
            yamlish.action_generate()

    def test_02i_ha_wizard_uses_scram_and_no_trust_by_default(self):
        # Tests [@ANCHOR: COMM_pg_ha_wizard]
        # G07: md5 is deprecated; trust on the local socket only when the administrator opts in.
        wizard = self._ha_wizard_texts()
        primary = yaml.safe_load(wizard.patroni_primary)
        initdb = {k: v for item in primary["bootstrap"]["initdb"] if isinstance(item, dict) for k, v in item.items()}
        self.assertEqual(initdb["auth-host"], "scram-sha-256")
        self.assertEqual(initdb["auth-local"], "scram-sha-256")
        for text in (wizard.patroni_primary, wizard.patroni_secondary, wizard.pgbouncer_ini):
            self.assertNotIn("md5", text)
            self.assertNotIn("trust", text)
        self.assertIn("auth_type = scram-sha-256", wizard.pgbouncer_ini)
        hba = yaml.safe_load(wizard.patroni_secondary)["postgresql"]["pg_hba"]
        self.assertIn("host replication replicator 10.0.0.1/32 scram-sha-256", hba)
        self.assertIn("host replication replicator 10.0.0.2/32 scram-sha-256", hba)
        self.assertNotIn("0.0.0.0/0", " ".join(hba))

    def test_02j_ha_wizard_local_trust_only_when_opted_in(self):
        # Tests [@ANCHOR: COMM_pg_ha_wizard]
        wizard = self._ha_wizard_texts(local_trust=True)
        primary = yaml.safe_load(wizard.patroni_primary)
        initdb = {k: v for item in primary["bootstrap"]["initdb"] if isinstance(item, dict) for k, v in item.items()}
        self.assertEqual(initdb["auth-local"], "trust")
        self.assertIn("local all all trust", primary["postgresql"]["pg_hba"])
        # Network logins stay scram-sha-256 either way.
        self.assertEqual(initdb["auth-host"], "scram-sha-256")
        self.assertNotIn("host all all trust", " ".join(primary["postgresql"]["pg_hba"]))

    def test_02a_ha_wizard_password_not_predictable(self):
        # Tests [@ANCHOR: COMM_pg_ha_wizard]
        # The replication password must never default to a fixed, predictable
        # value -- each wizard instance gets its own randomly generated secret.
        wizard1 = (
            self.env["pg.ha.wizard"]
            .with_user(self.admin)
            .create({"primary_ip": "10.0.0.1", "secondary_ip": "10.0.0.2"})
        )
        wizard2 = (
            self.env["pg.ha.wizard"]
            .with_user(self.admin)
            .create({"primary_ip": "10.0.0.1", "secondary_ip": "10.0.0.2"})
        )
        self.assertNotEqual(wizard1.replication_pass, "SecureRepPass123!")
        self.assertGreaterEqual(len(wizard1.replication_pass), 16)
        self.assertNotEqual(wizard1.replication_pass, wizard2.replication_pass)

    def test_02b_ha_wizard_needs_no_binary_on_the_odoo_host(self):
        # Tests [@ANCHOR: COMM_pg_ha_wizard]
        # Patroni, PgBouncer and etcd run on the database hosts; the wizard only writes text, so it used to refuse to
        # generate (and try to download them) on an Odoo host that has none of them.
        mock_which = self.safe_patch("shutil.which", return_value=None)
        wizard = self.env["pg.ha.wizard"].with_user(self.admin).create(
            {"primary_ip": "10.0.0.1", "secondary_ip": "10.0.0.2"}
        )
        wizard.action_generate()
        self.assertEqual(wizard.state, "generated")
        self.assertNotIn("_get_executable", dir(wizard))
        mock_which.assert_not_called()

    def test_03_views(self):
        # Tests [@ANCHOR: COMM_test_pg_config_views]
        
        # Tests [@ANCHOR: COMM_db_settings_audit]

        # Tests [@ANCHOR: COMM_db_pg_setting_init]
        v1 = self.env["database.pg.setting"].get_view(view_type="list")
        self.assertIn("setting", v1["arch"])

        v2 = self.env["pg.optimize.wizard"].get_view(view_type="form")
        self.assertIn("ram_gb", v2["arch"])

        v3 = self.env["pg.ha.wizard"].get_view(view_type="form")
        self.assertIn("primary_ip", v3["arch"])
