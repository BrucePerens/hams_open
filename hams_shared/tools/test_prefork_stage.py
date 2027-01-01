#!/usr/bin/env python3
# Copyright © Bruce Perens K6BP. AGPL-3.0.
import os
import shutil
import subprocess
import tempfile
import unittest

import prefork_stage


class TestPreforkStage(unittest.TestCase):
    def test_server_command_carries_production_limits(self):
        with tempfile.TemporaryDirectory() as addons:
            cmd = prefork_stage.server_command("/usr/bin/odoo", addons, "hams_test", 1, 2)
            os.mkdir(os.path.join(addons, prefork_stage.GUARD_MODULE))
            guarded = prefork_stage.server_command("/usr/bin/odoo", addons, "hams_test", 1, 2)
        self.assertNotIn(prefork_stage.GUARD_MODULE, cmd[1])
        self.assertIn(prefork_stage.GUARD_MODULE, guarded[1])
        self.assertIn("--proxy-mode", cmd)
        self.assertEqual(cmd[cmd.index("--workers") + 1], str(prefork_stage.WORKERS))
        self.assertEqual(cmd[cmd.index("--max-cron-threads") + 1], "2")
        self.assertEqual(cmd[cmd.index("--limit-time-real") + 1], "240")
        self.assertEqual(cmd[cmd.index("--limit-memory-soft-gevent") + 1], str(3 * 1024 * 1024 * 1024))

    def test_the_deployed_nginx_configuration_is_re_addressed_and_nginx_accepts_it(self):
        here = os.path.dirname(os.path.abspath(__file__))
        roots = [os.environ.get("HAMS_COM_TREE", ""), os.path.join(here, "..", "..", "..", "hams_com")]
        conf = prefork_stage.find_origin_conf(",".join(roots))
        if not conf or not shutil.which("nginx", path="/usr/sbin:/usr/bin"):
            self.skipTest("needs a hams_com checkout and nginx")
        with tempfile.TemporaryDirectory() as directory:
            main = prefork_stage.nginx_config(conf, directory, 20001, 20002, 20003)
            with open(os.path.join(directory, "origin.conf"), encoding="utf-8") as handle:
                text = handle.read()
            done = subprocess.run(["/usr/sbin/nginx", "-t", "-c", main, "-p", directory], capture_output=True, text=True)
        self.assertEqual(done.returncode, 0, done.stderr)
        for port in (20001, 20002, 20003):
            self.assertIn("127.0.0.1:%d" % port, text)

    def test_bad_log_lines(self):
        bad = [
            "2026-12-30 01:00:00,000 7 ERROR hams_test odoo.sql_db: bad query",
            "2026-12-30 01:00:00,000 7 WARNING ? odoo.service.server: Worker (9) CPU time limit (120/120s) reached.",
            "2026-12-30 01:00:00,000 7 WARNING ? odoo.service.server: Worker (9) virtual real time limit (240/240s) reached.",
            "2026-12-30 01:00:00,000 7 WARNING ? odoo.service.server: Gevent virtual memory limit reached: 2456604672",
        ]
        fine = ["2026-12-30 01:00:00,000 7 INFO hams_test odoo.addons.base.models.ir_cron: Job 'ERROR digest' starting",
                "2026-12-30 01:00:00,000 7 ERROR hams_test odoo.addons.ham_news.models.news_search: news search: both searches failed",
                "Traceback (most recent call last):"]
        self.assertEqual(prefork_stage.bad_log_lines("\n".join(bad + fine)), bad)
        # A traceback with no error line of its own still fails, and a record reports once.
        self.assertEqual(prefork_stage.bad_log_lines("Traceback (most recent call last):"), ["Traceback (most recent call last):"])

    def test_a_server_that_never_answers_fails_the_stage(self):
        def give_up(what, probe, timeout, interval=1.0):
            raise RuntimeError(what + ": nothing")

        original, prefork_stage.wait_for = prefork_stage.wait_for, give_up
        try:
            with tempfile.TemporaryDirectory() as tmp:
                problems = prefork_stage.run("/bin/true", tmp, "db", os.path.join(tmp, "log"))
        finally:
            prefork_stage.wait_for = original
        self.assertEqual(problems, ["HTTP worker: nothing"])


class RetriedWriteTests(unittest.TestCase):
    # Tests [@ANCHOR: prefork_stage:bad_log_lines]
    def test_a_statement_odoo_retries_is_not_a_failure_and_any_other_bad_query_is(self):
        head = "2027-01-01 10:01:22,114 1 ERROR t odoo.sql_db: bad query: b'UPDATE x'\n"
        retried = head + "ERROR: could not serialize access due to concurrent update\n"
        other = head + "ERROR: column \"y\" does not exist\n"
        self.assertEqual(prefork_stage.bad_log_lines(retried), [])
        self.assertEqual(prefork_stage.bad_log_lines(other), [head.rstrip("\n")])


if __name__ == "__main__":
    unittest.main()
