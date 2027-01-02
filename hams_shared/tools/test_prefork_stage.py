#!/usr/bin/env python3
# Copyright © Bruce Perens K6BP. AGPL-3.0.
import http.server
import os
import socket
import shutil
import subprocess
import tempfile
import threading
import unittest

import front_end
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

    def test_the_router_tls_server_and_origins_answer_as_one_chain(self):
        here = os.path.dirname(os.path.abspath(__file__))
        roots = [os.environ.get("HAMS_COM_TREE", ""), os.path.join(here, "..", "..", "..", "hams_com")]
        conf = prefork_stage.find_origin_conf(",".join(roots))
        if not conf or not os.path.exists(front_end.STREAM_MODULE) or not shutil.which("nginx", path="/usr/sbin:/usr/bin"):
            self.skipTest("needs a hams_com checkout, nginx and its stream module")

        class Odoo(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                self.send_response(200)
                self.send_header("Content-Security-Policy", "default-src 'self'")
                self.send_header("Set-Cookie", "session_id=1")
                self.send_header("Content-Length", "0")
                self.end_headers()

            def log_message(self, *args):
                pass

        backend = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Odoo)
        self.addCleanup(backend.server_close)
        threading.Thread(target=backend.serve_forever, daemon=True).start()
        self.addCleanup(backend.shutdown)
        port = backend.server_address[1]
        with tempfile.TemporaryDirectory() as directory:
            listen, sni = prefork_stage.free_port(), prefork_stage.free_port()
            main = prefork_stage.nginx_config(conf, directory, listen, port, port, sni)
            nginx = subprocess.Popen(["/usr/sbin/nginx", "-c", main, "-p", directory, "-e", "stderr"])
            try:
                prefork_stage.wait_for("nginx", lambda: socket.create_connection(("127.0.0.1", sni), 1), 30)
                prefork_stage.check_tls_chain(sni, os.path.join(directory, "front.crt"), True)
                # Tests [@ANCHOR: prefork_stage:check_published_files]
                prefork_stage.check_published_files("http://127.0.0.1:%d" % listen, os.path.join(directory, "files"))
            finally:
                nginx.terminate()
                nginx.wait(timeout=30)

    def test_the_test_proxy_template_is_accepted_by_nginx(self):
        here = os.path.dirname(os.path.abspath(__file__))
        roots = [os.environ.get("HAMS_COM_TREE", ""), os.path.join(here, "..", "..", "..", "hams_com")]
        conf = prefork_stage.find_origin_conf(",".join(roots))
        if not conf or not shutil.which("nginx", path="/usr/sbin:/usr/bin"):
            self.skipTest("needs a hams_com checkout and nginx")
        with tempfile.TemporaryDirectory() as directory:
            cert, key, spki = front_end.make_certificate(directory)
            text = front_end.test_proxy_template(conf)
            for mark, value in (("@DIR@", directory), ("@HTTPS@", "127.0.0.1:20443"), ("@INNER@", "127.0.0.1:20444"),
                                ("@ODOO@", "127.0.0.1:20445"), ("@CERT@", cert), ("@KEY@", key)):
                text = text.replace(mark, value)
            main = os.path.join(directory, "nginx.conf")
            with open(main, "w", encoding="utf-8") as handle:
                handle.write(text)
            done = subprocess.run(["/usr/sbin/nginx", "-t", "-c", main, "-p", directory, "-e", "stderr"], capture_output=True, text=True)
        self.assertEqual(done.returncode, 0, done.stderr)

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
