#!/usr/bin/env python3
# Copyright © Bruce Perens K6BP. AGPL-3.0.
"""Tests of scale_stage.py and scale_clone.py, against a throwaway PostgreSQL server made for the run."""
import contextlib
import datetime
import io
import os
import subprocess
import tempfile
import unittest

import psycopg2

import infrastructure
import scale_clone
import scale_stage
import test

SCHEMA = """
CREATE TABLE thing (id serial PRIMARY KEY, name varchar NOT NULL UNIQUE, note text);
CREATE TABLE ir_cron (id serial PRIMARY KEY, active boolean);
CREATE TABLE ir_mail_server (id serial PRIMARY KEY, active boolean, smtp_host varchar, smtp_user varchar, smtp_pass varchar);
CREATE TABLE ir_config_parameter (id serial PRIMARY KEY, key varchar UNIQUE, value text NOT NULL);
CREATE TABLE res_users (id serial PRIMARY KEY, login varchar, password varchar, access_token varchar);
CREATE TABLE hook (id serial PRIMARY KEY, webhook_url varchar NOT NULL, api_key bytea, token_count integer);
INSERT INTO thing (name, note) VALUES ('seed', 'kept');
INSERT INTO ir_cron (active) VALUES (TRUE);
INSERT INTO ir_mail_server (active, smtp_host, smtp_pass) VALUES (TRUE, 'mail.real.example', 'pw');
INSERT INTO ir_config_parameter (key, value) VALUES ('database.secret', 'old'), ('x.api_key', 'k'), ('web.base.url', 'u');
INSERT INTO res_users (login, password, access_token) VALUES ('a', 'h1', 't1'), ('admin', 'h2', NULL);
INSERT INTO hook (webhook_url, api_key, token_count) VALUES ('https://real.example/h', '\\x01', 3);
"""


class TestAgainstPostgres(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix="scale_pg_")
        data = os.path.join(cls.tmp.name, "data")
        cls.pg_ctl = infrastructure.get_pg_bin("pg_ctl")
        subprocess.run([infrastructure.get_pg_bin("initdb"), "-D", data, "-A", "trust", "-U", "t"],
                       check=True, capture_output=True)
        subprocess.run([cls.pg_ctl, "-D", data, "-w", "-l", os.path.join(cls.tmp.name, "log"), "-o",
                        "-c listen_addresses='' -k %s" % cls.tmp.name, "start"], check=True, capture_output=True)
        cls.data = data

    @classmethod
    def tearDownClass(cls):
        subprocess.run([cls.pg_ctl, "-D", cls.data, "-m", "immediate", "stop"], check=False, capture_output=True)
        cls.tmp.cleanup()

    def setUp(self):
        self.connection = psycopg2.connect(host=self.tmp.name, user="t", dbname="postgres")
        with self.connection, self.connection.cursor() as cursor:
            cursor.execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;" + SCHEMA)

    def tearDown(self):
        self.connection.close()

    def one(self, query):
        with self.connection, self.connection.cursor() as cursor:
            cursor.execute(query)
            return cursor.fetchall()

    def test_load_table_clones_the_template(self):
        plan = scale_stage.Table("thing", 10, {"name": "'t' || (g %% 100)".replace("%%", "%")}, "test", "name = 'seed'")
        self.assertEqual(scale_stage.load_table(self.connection, plan, 0.5, say=lambda _line: None), 5)
        self.assertEqual(self.one("SELECT count(*), count(*) FILTER (WHERE note = 'kept') FROM thing"), [(6, 6)])

    def test_a_large_load_rebuilds_the_secondary_indexes(self):
        original, scale_stage.BATCH = scale_stage.BATCH, 4
        self.addCleanup(setattr, scale_stage, "BATCH", original)
        with self.connection, self.connection.cursor() as cursor:
            cursor.execute("CREATE INDEX thing_note_index ON thing (note) WHERE note LIKE 'k%%'")
        plan = scale_stage.Table("thing", 10, {"name": "'t' || g"}, "test", "name = 'seed'")
        self.assertEqual(scale_stage.load_table(self.connection, plan, 1, say=lambda _line: None), 10)
        self.assertEqual(self.one("SELECT indexname FROM pg_indexes WHERE tablename = 'thing' ORDER BY 1"),
                         [("thing_name_key",), ("thing_note_index",), ("thing_pkey",)])

    def test_load_table_refuses_a_stale_plan_and_skips_an_absent_table(self):
        with self.assertRaisesRegex(RuntimeError, "gone"):
            scale_stage.load_table(self.connection, scale_stage.Table("thing", 1, {"gone": "g"}, "test"), 1, say=str)
        self.assertEqual(scale_stage.load_table(self.connection, scale_stage.Table("nothing", 1, {}, "t"), 1, say=str), 0)

    def test_neutralize(self):
        login, password = scale_clone.neutralize(self.connection, say=lambda _line: None)
        self.assertEqual(login, "admin")
        self.assertEqual(self.one("SELECT login, password, access_token FROM res_users WHERE password IS NOT NULL"),
                         [("admin", password, None)])
        self.assertNotEqual(self.one("SELECT access_token FROM res_users WHERE login = 'a'"), [("t1",)])
        self.assertEqual(self.one("SELECT active, smtp_host, smtp_pass FROM ir_mail_server"), [(False, "invalid.invalid", None)])
        self.assertEqual(self.one("SELECT key FROM ir_config_parameter ORDER BY key"), [("database.secret",), ("web.base.url",)])
        self.assertNotEqual(self.one("SELECT value FROM ir_config_parameter WHERE key = 'database.secret'"), [("old",)])
        url, key, count = self.one("SELECT webhook_url, api_key, token_count FROM hook")[0]
        self.assertNotIn("real", url)
        self.assertIsNone(key)
        self.assertEqual(count, 3)
        with self.connection, self.connection.cursor() as cursor:
            self.assertEqual(scale_clone.neutralized_problems(cursor), [])
            cursor.execute("UPDATE ir_cron SET active = TRUE")
            self.assertEqual(scale_clone.neutralized_problems(cursor), ["1 active crons"])


class TestRunScaleStage(unittest.TestCase):
    # Tests [@ANCHOR: test:run_scale_stage]
    def test_a_problem_or_an_exception_fails_the_run(self):
        original = scale_stage.run
        self.addCleanup(setattr, scale_stage, "run", original)

        def fail(*_args):
            raise RuntimeError("no tablespace")

        for replacement, status in ((lambda *_args: [], 0), (lambda *_args: ["slow page"], 1), (fail, 1)):
            scale_stage.run = replacement
            with contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(test.run_scale_stage("a", "db", "/tmp", 0, 1.0), status)


class TestPure(unittest.TestCase):
    def test_isolation_refuses_any_interface_or_route_but_loopback(self):
        with tempfile.TemporaryDirectory() as tmp:
            dev, routes = os.path.join(tmp, "dev"), os.path.join(tmp, "route")
            for path, text in ((dev, "h\nh\n  lo: 0\n"), (routes, "h\n")):
                with open(path, "w") as handle:
                    handle.write(text)
            self.assertEqual(scale_clone.isolation_problems(dev, routes), [])
            with open(dev, "a") as handle:
                handle.write("eth0: 1\n")
            with open(routes, "a") as handle:
                handle.write("eth0\t00000000\n")
            self.assertEqual(scale_clone.isolation_problems(dev, routes), ["network interface eth0", "a route through eth0"])

    def test_this_process_is_not_isolated(self):
        self.assertTrue(scale_clone.isolation_problems())

    def test_prune_removes_old_stopped_clones_only(self):
        with tempfile.TemporaryDirectory() as root:
            for name in ("2026-01-01", "2026-01-02", "2026-03-01", "s"):
                os.makedirs(os.path.join(root, name, "pgdata"))
            open(os.path.join(root, "2026-01-02", "pgdata", "postmaster.pid"), "w").close()
            removed = scale_clone.prune(root, 7, datetime.date(2026, 3, 2), say=lambda _line: None)
            self.assertEqual(removed, ["2026-01-01"])
            self.assertEqual(sorted(os.listdir(root)), ["2026-01-02", "2026-03-01", "s"])

    def test_p95_and_slow_statements(self):
        self.assertEqual(scale_stage.p95(list(range(1, 21))), 19)
        log = "x SLOWSQL 120 ms SELECT a\ny SLOWSQL 900 ms SELECT b\nz SLOWSQL 150 ms SELECT a\n"
        self.assertEqual(scale_stage.slow_statements(log), [(1, 900, "SELECT b"), (2, 150, "SELECT a")])

    def test_plans_are_found_once_per_repository(self):
        with tempfile.TemporaryDirectory() as repo:
            os.makedirs(os.path.join(repo, "devbox_tools"))
            with open(os.path.join(repo, "devbox_tools", "scale_plan.py"), "w") as handle:
                handle.write("TABLES = []\nPAGES = []\n")
            self.assertEqual(len(scale_stage.load_plans(repo + "," + repo)), 1)


if __name__ == "__main__":
    unittest.main()
