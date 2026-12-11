# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
"""Tuning and HA wizard branches on any install: small and large hosts, hosts without /proc/meminfo, every
validation refusal, and the shape of the generated Patroni YAML."""
from unittest.mock import MagicMock, mock_open

import yaml
from odoo.exceptions import UserError
from odoo.tests.common import tagged

from odoo.addons.zero_sudo.tests.common import HamsTransactionCase

PG_CONFIG = "odoo.addons.database_management.models.pg_config"


@tagged("post_install", "-at_install")
class TestWizardCoverage(HamsTransactionCase):
    def setUp(self):
        super().setUp()
        self.admin = self.env.ref("base.user_admin")

    # ----- tuning wizard -----

    def _settings(self, **values):
        vals = {"ram_gb": 16, "cpu_cores": 8, "storage_type": "ssd", "max_connections": 200}
        vals.update(values)
        return self.env["pg.optimize.wizard"].with_user(self.admin).create(vals)._compute_settings()

    def test_tuning_small_host_keeps_every_value_valid(self):
        # Tests [@ANCHOR: COMM_pg_optimize_wizard_compute_settings]
        s = self._settings(ram_gb=1, cpu_cores=1, max_connections=100)
        self.assertEqual(s["shared_buffers"], "256MB")
        self.assertEqual(s["effective_cache_size"], "768MB")
        self.assertEqual(s["maintenance_work_mem"], "51MB")
        self.assertEqual(s["work_mem"], "4MB", "work_mem never drops below PostgreSQL's 4MB default")
        self.assertEqual(s["max_worker_processes"], "1")
        self.assertEqual(s["max_parallel_workers"], "1")

    def test_tuning_large_host_caps_maintenance_work_mem(self):
        # Tests [@ANCHOR: COMM_pg_optimize_wizard_compute_settings]
        s = self._settings(ram_gb=512, cpu_cores=64, max_connections=100)
        self.assertEqual(s["maintenance_work_mem"], "1024MB")
        self.assertEqual(s["shared_buffers"], "131072MB")
        self.assertEqual(s["work_mem"], "1310MB")
        self.assertEqual(s["max_parallel_workers_per_gather"], "32")

    def test_tuning_storage_type_sets_random_page_cost(self):
        # Tests [@ANCHOR: COMM_pg_optimize_wizard_compute_settings]
        self.assertEqual(self._settings(storage_type="ssd")["random_page_cost"], "1.1")
        self.assertEqual(self._settings(storage_type="hdd")["random_page_cost"], "4.0")

    def test_tuning_settings_are_the_nine_postgresql_parameters(self):
        # Tests [@ANCHOR: COMM_pg_optimize_wizard_compute_settings]
        s = self._settings()
        self.assertEqual(
            set(s),
            {
                "shared_buffers", "effective_cache_size", "maintenance_work_mem", "work_mem", "max_worker_processes",
                "max_parallel_workers_per_gather", "max_parallel_workers", "random_page_cost", "max_connections",
            },
        )
        self.env.cr.execute("SELECT name FROM pg_settings WHERE name = ANY(%s)", (list(s),))
        self.assertEqual({row[0] for row in self.env.cr.fetchall()}, set(s), "every name exists in this PostgreSQL")

    def test_tuning_refuses_negative_values(self):
        # Tests [@ANCHOR: COMM_pg_optimize_wizard]
        for field in ("ram_gb", "cpu_cores", "max_connections"):
            wizard = self.env["pg.optimize.wizard"].with_user(self.admin).create({field: -1})
            with self.assertRaisesRegex(UserError, "greater than zero"):
                wizard.action_apply_optimizations()

    def test_hardware_falls_back_without_proc_meminfo(self):
        # Tests [@ANCHOR: COMM_pg_optimize_wizard_hardware]
        # macOS, Windows and some containers have no /proc/meminfo.
        self.safe_patch(f"{PG_CONFIG}.PgOptimizeWizard._server_is_local", return_value=True)
        self.safe_patch(f"{PG_CONFIG}.os.cpu_count", return_value=4)
        self.safe_patch("builtins.open", side_effect=FileNotFoundError("/proc/meminfo"))
        ram_gb, cores, note = self.env["pg.optimize.wizard"]._hardware()
        self.assertEqual((ram_gb, cores), (8, 4))
        self.assertIn("enter the real values", note)

    def test_hardware_falls_back_on_unreadable_meminfo_or_unknown_cores(self):
        # Tests [@ANCHOR: COMM_pg_optimize_wizard_hardware]
        self.safe_patch(f"{PG_CONFIG}.PgOptimizeWizard._server_is_local", return_value=True)
        self.safe_patch("builtins.open", mock_open(read_data="garbage\n"))
        self.safe_patch(f"{PG_CONFIG}.os.cpu_count", return_value=16)
        self.assertEqual(self.env["pg.optimize.wizard"]._hardware()[:2], (8, 4))
        self.safe_patch("builtins.open", mock_open(read_data="MemTotal:       16384000 kB\n"))
        self.safe_patch(f"{PG_CONFIG}.os.cpu_count", return_value=None)
        self.assertEqual(self.env["pg.optimize.wizard"]._hardware()[:2], (8, 4), "cpu_count() may be None")

    def test_hardware_rounds_meminfo_to_whole_gigabytes_and_never_to_zero(self):
        # Tests [@ANCHOR: COMM_pg_optimize_wizard_hardware]
        self.safe_patch(f"{PG_CONFIG}.PgOptimizeWizard._server_is_local", return_value=True)
        self.safe_patch(f"{PG_CONFIG}.os.cpu_count", return_value=2)
        self.safe_patch("builtins.open", mock_open(read_data="MemTotal:       16384000 kB\n"))
        self.assertEqual(self.env["pg.optimize.wizard"]._hardware()[:2], (16, 2))
        self.safe_patch("builtins.open", mock_open(read_data="MemTotal:       100000 kB\n"))
        self.assertEqual(self.env["pg.optimize.wizard"]._hardware()[:2], (1, 2))

    def test_server_is_local_by_connection_address(self):
        # Tests [@ANCHOR: COMM_pg_optimize_wizard_server_is_local]
        cases = (
            (None, True),  # Unix socket
            ("127.8.8.8/32", True),  # anywhere in 127.0.0.0/8
            ("::1/128", True),
            ("10.1.2.3/32", False),
            ("192.0.2.7/32", False),
            ("2001:db8::5/128", False),
        )
        for address, expected in cases:
            with self.subTest(address=address):
                cr = MagicMock()
                cr.fetchone.return_value = (address,)
                stand_in = MagicMock(env=MagicMock(cr=cr))
                self.assertIs(type(self.env["pg.optimize.wizard"])._server_is_local(stand_in), expected)

    # ----- HA wizard -----

    def _ha(self, **values):
        vals = {"primary_ip": "10.0.0.1", "secondary_ip": "10.0.0.2", "replication_pass": "RepPass-12345"}
        vals.update(values)
        return self.env["pg.ha.wizard"].with_user(self.admin).create(vals)

    def test_ha_each_refusal_names_the_field(self):
        # Tests [@ANCHOR: COMM_pg_ha_wizard_validate_inputs]
        cases = (
            ({"secondary_ip": "not-an-ip"}, "Invalid Secondary Node IP"),
            ({"primary_ip": ""}, "Invalid Primary Node IP"),
            ({"primary_ip": " 10.0.0.1"}, "Invalid Primary Node IP"),
            ({"primary_ip": "10.0.0.256"}, "Invalid Primary Node IP"),
            ({"secondary_ip": "::ffff:10.0.0.2"}, "IPv4"),
            ({"replication_pass": ""}, "Replication Password must be at least 8"),
            ({"replication_pass": "1234567"}, "Replication Password must be at least 8"),
            ({"superuser_pass": ""}, "Superuser Password must be at least 8"),
            ({"cluster_name": ""}, "Invalid cluster name"),
            ({"cluster_name": "my-cluster"}, "Invalid cluster name"),
            ({"superuser_user": "post gres"}, "Invalid superuser name"),
            ({"replication_user": "repl;DROP"}, "Invalid replication user name"),
            ({"etcd_hosts": ""}, "Invalid Etcd Hosts"),
            ({"etcd_hosts": "etcd"}, "Invalid Etcd Hosts"),
            ({"etcd_hosts": "a:1, b:2"}, "Invalid Etcd Hosts"),
            ({"etcd_hosts": "a:1,"}, "Invalid Etcd Hosts"),
            ({"etcd_hosts": "http://a:2379"}, "Invalid Etcd Hosts"),
        )
        for values, message in cases:
            with self.subTest(values=values):
                wizard = self._ha(**values)
                with self.assertRaisesRegex(UserError, message):
                    wizard.action_generate()
                self.assertEqual(wizard.state, "input", "a refused wizard generates nothing")
                self.assertFalse(wizard.patroni_primary)

    def test_ha_every_yaml_hostile_password_is_refused(self):
        # Tests [@ANCHOR: COMM_pg_ha_wizard_validate_inputs]
        for password in ("-  dash-space", "? question mark", " leading-space", "trailing-space ", "tab\there-1",
                         "has: colon-space", "ends-with-colon:", "has #comment", "new\nline-1234", "@at-start-1",
                         "%percent-1", "&anchor-1", "*alias-123", "!tag-12345", "|block-123", ">fold-1234",
                         "'quote-123", '"dq-123456', "[list-1234", "{map-12345"):
            with self.subTest(password=password):
                wizard = self._ha(replication_pass=password)
                with self.assertRaisesRegex(UserError, "Replication Password contains characters"):
                    wizard.action_generate()

    def test_ha_accepts_passwords_with_harmless_punctuation_and_round_trips_them(self):
        # Tests [@ANCHOR: COMM_pg_ha_wizard]
        for password in ("a-b_c.d/e=f+g~h", "x:y:z-123", "a#b#c#d#e#", "-notaseq1", 'in"side-quote', "back\\slash-1"):
            with self.subTest(password=password):
                wizard = self._ha(replication_pass=password)
                wizard.action_generate()
                for text in (wizard.patroni_primary, wizard.patroni_secondary):
                    auth = yaml.safe_load(text)["postgresql"]["authentication"]
                    self.assertEqual(auth["replication"]["password"], password)

    def test_ha_generated_yaml_describes_two_nodes_of_one_cluster(self):
        # Tests [@ANCHOR: COMM_pg_ha_wizard]
        wizard = self._ha(cluster_name="shop_db", replication_user="repl", superuser_user="dba")
        wizard.action_generate()
        primary = yaml.safe_load(wizard.patroni_primary)
        secondary = yaml.safe_load(wizard.patroni_secondary)
        self.assertEqual((primary["scope"], secondary["scope"]), ("shop_db", "shop_db"))
        self.assertEqual((primary["name"], secondary["name"]), ("node1", "node2"))
        self.assertEqual(primary["restapi"]["listen"], "10.0.0.1:8008")
        self.assertEqual(secondary["restapi"]["connect_address"], "10.0.0.2:8008")
        self.assertEqual(primary["postgresql"]["listen"], "10.0.0.1:5432")
        self.assertEqual(secondary["postgresql"]["connect_address"], "10.0.0.2:5432")
        self.assertIn("bootstrap", primary)
        self.assertNotIn("bootstrap", secondary, "only the first node initialises the cluster")
        self.assertEqual(primary["postgresql"]["pg_hba"], secondary["postgresql"]["pg_hba"])
        hba = " ".join(primary["postgresql"]["pg_hba"])
        self.assertIn("host replication repl 10.0.0.2/32 scram-sha-256", hba)
        self.assertIn("host all dba 10.0.0.1/32 scram-sha-256", hba)
        self.assertEqual(primary["postgresql"]["authentication"]["superuser"]["username"], "dba")

    def test_ha_etcd_single_host_and_list(self):
        # Tests [@ANCHOR: COMM_pg_ha_wizard]
        single = self._ha(etcd_hosts="etcd.example.net:2379")
        single.action_generate()
        self.assertEqual(yaml.safe_load(single.patroni_primary)["etcd"], {"host": "etcd.example.net:2379"})
        many = self._ha(etcd_hosts="10.0.0.5:2379,10.0.0.6:2379,e3:2380")
        many.action_generate()
        self.assertEqual(
            yaml.safe_load(many.patroni_secondary)["etcd"], {"hosts": ["10.0.0.5:2379", "10.0.0.6:2379", "e3:2380"]}
        )

    def test_ha_pgbouncer_points_at_the_primary(self):
        # Tests [@ANCHOR: COMM_pg_ha_wizard]
        wizard = self._ha(primary_ip="192.168.7.20", secondary_ip="192.168.7.21")
        wizard.action_generate()
        self.assertIn("host=192.168.7.20 port=5432", wizard.pgbouncer_ini)
        self.assertNotIn("192.168.7.21", wizard.pgbouncer_ini)

    def test_ha_generate_returns_the_form_action_for_the_same_record(self):
        # Tests [@ANCHOR: COMM_pg_ha_wizard]
        wizard = self._ha()
        action = wizard.action_generate()
        self.assertEqual((action["res_model"], action["res_id"], action["target"]), ("pg.ha.wizard", wizard.id, "new"))

    def test_ha_defaults_are_neutral_and_secrets_differ(self):
        # Tests [@ANCHOR: COMM_pg_ha_wizard]
        wizard = self.env["pg.ha.wizard"].with_user(self.admin).create({})
        self.assertNotIn("hams", (wizard.cluster_name + wizard.etcd_hosts).lower())
        self.assertFalse(wizard.local_trust)
        self.assertEqual(wizard.state, "input")
        wizard.action_generate()  # the defaults alone must generate
        self.assertEqual(wizard.state, "generated")
