# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
import datetime
import json
from odoo import fields
import os
import socket
import ssl
import tempfile
import time
from unittest.mock import MagicMock

from odoo.tests.common import tagged
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase

# Utilize implicit namespace packages instead of sys.path manipulation
import odoo.addons.pager_duty.daemon.generalized_monitor as generalized_monitor


from odoo.tools import mute_logger


@tagged("post_install", "-at_install")
class TestMonitorExhaustive(HamsTransactionCase):

    @mute_logger("generalized_monitor")
    def test_01_smtp_fallback(self):
        # Tests [@ANCHOR: daemon_report_incident]

        # Tests [@ANCHOR: pager_duty:fallback_notify]
        """Verify that if the Odoo client crashes, the report gracefully triggers the SMTP fallback."""
        mock_smtp = self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.smtplib.SMTP"
        )

        generalized_monitor.LAST_OUTBOUND.clear()  # the e-mail is sent at most once an hour per source
        orig_env = dict(os.environ)
        os.environ.update(
            {"PAGER_FALLBACK_EMAIL": "admin@test.com", "SMTP_HOST": "smtp.test.com"}
        )

        try:
            mock_client = MagicMock()
            mock_client.execute.side_effect = Exception(
                "Connection Refused (Odoo Down)"
            )

            mock_smtp_instance = MagicMock()
            mock_smtp.return_value.__enter__.return_value = mock_smtp_instance

            generalized_monitor.report(
                mock_client, "Database Check", "Lost connection to Postgres"
            )

            mock_client.execute.assert_called_once()
            mock_smtp.assert_called_with("smtp.test.com", 587, timeout=10)
            mock_smtp_instance.send_message.assert_called_once()

            em_arg = mock_smtp_instance.send_message.call_args[0][0]
            self.assertIn("Lost connection to Postgres", em_arg.get_content())
            self.assertEqual(em_arg["To"], "admin@test.com")
        finally:
            os.environ.clear()
            os.environ.update(orig_env)

    def test_02_parse_env_util(self):
        # Tests [@ANCHOR: pager_duty:parse_env]
        """Verify environment variable injection from YAML configs."""
        orig_env = dict(os.environ)
        os.environ["TEST_DB_NAME"] = "test_db_123"
        try:
            self.assertEqual(
                generalized_monitor.parse_env("ENV:TEST_DB_NAME"), "test_db_123"
            )
            self.assertEqual(
                generalized_monitor.parse_env("HardcodedString"), "HardcodedString"
            )
            self.assertEqual(generalized_monitor.parse_env(8080), 8080)
        finally:
            os.environ.clear()
            os.environ.update(orig_env)

    def test_03_system_checks(self):
        # Tests [@ANCHOR: daemon_execute_check]
        """Exhaustively verify Disk, Memory, CPU, IO Wait, and Steal metrics."""
        mock_psutil = self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.psutil"
        )
        # Disk
        mock_psutil.disk_usage.return_value.percent = 95
        success, msg = generalized_monitor.execute_check(
            {
                "type": "system",
                "target": "disk",
                "critical": 90,
                "partition": "/dev/sda1",
            }
        )
        self.assertFalse(success)
        self.assertIn("Disk space", msg)
        self.assertIn("/dev/sda1", msg)

        mock_psutil.disk_usage.return_value.percent = 80
        success, msg = generalized_monitor.execute_check(
            {"type": "system", "target": "disk", "critical": 90}
        )
        self.assertTrue(success)

        # Memory
        mock_psutil.virtual_memory.return_value.percent = 95
        success, msg = generalized_monitor.execute_check(
            {"type": "system", "target": "memory", "critical": 90}
        )
        self.assertFalse(success)

        # CPU
        mock_psutil.cpu_percent.return_value = 95
        success, msg = generalized_monitor.execute_check(
            {"type": "system", "target": "cpu", "critical": 90}
        )
        self.assertFalse(success)

        # IO Wait & Steal
        mock_times = MagicMock()
        mock_times.iowait = 95
        mock_times.steal = 95
        mock_psutil.cpu_times_percent.return_value = mock_times
        success, msg = generalized_monitor.execute_check(
            {"type": "system", "target": "iowait", "critical": 90}
        )
        self.assertFalse(success)
        success, msg = generalized_monitor.execute_check(
            {"type": "system", "target": "steal", "critical": 90}
        )
        self.assertFalse(success)

    def test_04_dns_checks(self):
        """Verify un-cached root DNS lookup via dig with socket fallback."""
        mock_which = self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.shutil.which"
        )
        mock_which.return_value = "/bin/mock"
        mock_run = self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.subprocess.run"
        )
        mock_gethost = self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.socket.gethostbyname"
        )

        # Test Dig Success
        mock_run.return_value.returncode = 0
        mock_run.return_value.stdout = "example.com"
        success, msg = generalized_monitor.execute_check(
            {"type": "dns", "target": "example.com"}
        )
        self.assertTrue(success)

        # Test Fallback Success
        mock_run.return_value.returncode = 1
        mock_gethost.return_value = "1.2.3.4"
        success, msg = generalized_monitor.execute_check(
            {"type": "dns", "target": "example.com"}
        )
        self.assertTrue(success)

        # Test Total Failure
        mock_gethost.side_effect = socket.gaierror("NXDOMAIN")
        success, msg = generalized_monitor.execute_check(
            {"type": "dns", "target": "example.com"}
        )
        self.assertFalse(success)
        self.assertIn("DNS resolution failed", msg)

    def test_05_http_checks(self):
        """Verify payload matching and 500 error detection on HTTP endpoints."""
        mock_urlopen = self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.urllib.request.urlopen"
        )
        mock_resp = MagicMock()
        mock_resp.status = 200
        mock_resp.read.return_value = b'{"status": "ok"}'
        mock_urlopen.return_value.__enter__.return_value = mock_resp

        # Success
        success, msg = generalized_monitor.execute_check(
            {"type": "http", "target": "http://test", "expect": "ok"}
        )
        self.assertTrue(success)

        # Mismatch
        success, msg = generalized_monitor.execute_check(
            {"type": "http", "target": "http://test", "expect": "failed"}
        )
        self.assertFalse(success)
        self.assertIn("mismatch", msg)

        # HTTP 500
        mock_resp.status = 500
        success, msg = generalized_monitor.execute_check(
            {"type": "http", "target": "http://test"}
        )
        self.assertFalse(success)
        self.assertIn("HTTP status 500", msg)

    def test_05b_http_check_cuts_off_an_endless_body(self):
        """A target that never stops sending is read only up to the body cap, never to the end."""
        asked = []

        class EndlessBody:
            status = 200

            def read(self, size=-1):
                asked.append(size)
                if size is None or size < 0 or size > 2 * generalized_monitor.MAX_CHECK_BODY_BYTES:
                    raise AssertionError("the check read an unbounded body")
                return b"x" * size

        mock_urlopen = self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.urllib.request.urlopen"
        )
        mock_urlopen.return_value.__enter__.return_value = EndlessBody()
        success, msg = generalized_monitor.execute_check(
            {"type": "http", "target": "http://test", "expect": "nothere"}
        )
        self.assertFalse(success)
        self.assertIn("mismatch", msg)
        self.assertEqual(asked, [generalized_monitor.MAX_CHECK_BODY_BYTES])

    def test_06_tcp_checks(self):
        """Verify raw hex socket handshakes (e.g. RabbitMQ AMQP)."""
        mock_conn = self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.socket.create_connection"
        )
        mock_socket = MagicMock()
        mock_conn.return_value.__enter__.return_value = mock_socket
        mock_socket.recv.return_value = b"+PONG"

        # String send/expect
        success, msg = generalized_monitor.execute_check(
            {
                "type": "tcp",
                "target": "redis",
                "port": 6379,
                "send": "PING",
                "expect": "+PONG",
            }
        )
        self.assertTrue(success)

        # Mismatch
        mock_socket.recv.return_value = b"ERR"
        success, msg = generalized_monitor.execute_check(
            {"type": "tcp", "target": "redis", "port": 6379, "expect": "+PONG"}
        )
        self.assertFalse(success)

        # Hex send
        success, msg = generalized_monitor.execute_check(
            {"type": "tcp", "target": "rabbitmq", "port": 5672, "send_hex": "414d5150"}
        )
        self.assertTrue(success)
        mock_socket.sendall.assert_called_with(b"AMQP")

    def test_07_postgres_and_anomaly(self):
        """Verify raw database pinging and custom SQL mathematical anomaly detection."""
        mock_psycopg2 = self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.psycopg2"
        )
        mock_conn = MagicMock()
        mock_psycopg2.connect.return_value = mock_conn
        mock_cursor = MagicMock()
        mock_conn.cursor.return_value.__enter__.return_value = mock_cursor
        mock_cursor.fetchone.return_value = [10]

        # Basic Postgres Ping
        success, msg = generalized_monitor.execute_check({"type": "postgres"})
        self.assertTrue(success)

        # Anomaly - Above Threshold
        success, msg = generalized_monitor.execute_check(
            {"type": "anomaly", "critical": 5}
        )
        self.assertTrue(success)

        # Anomaly - Below Threshold
        success, msg = generalized_monitor.execute_check(
            {"type": "anomaly", "critical": 15}
        )
        self.assertFalse(success)
        self.assertIn("Breached", msg)

    def test_08_ssl_checks(self):
        """Verify Let's Encrypt certificate expiration date math."""
        self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.socket.create_connection"
        )
        mock_ssl_ctx = self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.ssl.create_default_context"
        )

        mock_ctx = MagicMock()
        mock_ssl_ctx.return_value = mock_ctx
        mock_ssock = MagicMock()
        mock_ctx.wrap_socket.return_value.__enter__.return_value = mock_ssock

        # Future Cert
        future_date = fields.Datetime.now() + datetime.timedelta(days=20)
        mock_ssock.getpeercert.return_value = {
            "notAfter": future_date.strftime("%b %d %H:%M:%S %Y GMT")
        }

        success, msg = generalized_monitor.execute_check(
            {"type": "ssl", "target": "example.com", "critical": 14}
        )
        self.assertTrue(success)

        # Expiring Cert
        expiring_date = fields.Datetime.now() + datetime.timedelta(days=5)
        mock_ssock.getpeercert.return_value = {
            "notAfter": expiring_date.strftime("%b %d %H:%M:%S %Y GMT")
        }

        success, msg = generalized_monitor.execute_check(
            {"type": "ssl", "target": "example.com", "critical": 14}
        )
        self.assertFalse(success)
        self.assertIn("expires in", msg)

    def test_09_process_wrappers(self):
        # Tests [@ANCHOR: pager_duty:ensure_executable]
        """Verify synthetic journey scripts, logrotate, nginx syntax, and cloudflared tunnel checks."""
        mock_which = self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.shutil.which"
        )
        mock_which.return_value = "/bin/mock"
        mock_run = self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.subprocess.run"
        )
        mock_run.return_value.returncode = 0

        # Synthetic
        success, msg = generalized_monitor.execute_check(
            {"type": "synthetic", "script": "/bin/true"}
        )
        self.assertTrue(success)

        mock_run.return_value.returncode = 1
        mock_run.return_value.stderr = "Execution failed"
        success, msg = generalized_monitor.execute_check(
            {"type": "synthetic", "script": "/bin/false"}
        )
        self.assertFalse(success)
        self.assertIn("Execution failed", msg)

        # pg_dump
        mock_run.return_value.returncode = 0
        success, msg = generalized_monitor.execute_check(
            {"type": "pg_dump", "dbname": "test"}
        )
        self.assertTrue(success)

        # nginx
        success, msg = generalized_monitor.execute_check({"type": "nginx"})
        self.assertTrue(success)

        # logrotate
        success, msg = generalized_monitor.execute_check({"type": "logrotate"})
        self.assertTrue(success)

        # cloudflared
        success, msg = generalized_monitor.execute_check(
            {"type": "cloudflared", "target": "my-tunnel"}
        )
        self.assertTrue(success)

    def test_10_certbot_check(self):
        # Tests [@ANCHOR: daemon_verify_dependencies]
        """Verify the Certbot readiness pipeline (API, DNS IP Match, certificate expiry)."""
        mock_which = self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.shutil.which"
        )
        mock_which.return_value = "/usr/bin/certbot"
        self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.subprocess.run"
        )
        mock_urlopen = self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.urllib.request.urlopen"
        )

        # Pass API Check
        mock_api_resp = MagicMock()
        mock_api_resp.status = 200
        mock_urlopen.return_value.__enter__.return_value = mock_api_resp

        # No domains to check: passes without asking any server.
        success, msg = generalized_monitor.execute_check({"type": "certbot"})
        self.assertTrue(success)

        # A domain whose served certificate is bad fails the check.
        self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.certbot_domain_problem", return_value=None
        )
        self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.served_cert_problem",
            return_value="The certificate served for a.test expires in under 14 days",
        )
        mock_urlopen.return_value.__enter__.return_value.read.return_value = b"198.51.100.1"
        success, msg = generalized_monitor.execute_check({"type": "certbot", "target": "a.test"})
        self.assertFalse(success)
        self.assertIn("a.test", msg)

    def test_11_smtp_dryrun(self):
        """Verify SMTP pre-flight handshake."""
        mock_smtp = self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.smtplib.SMTP"
        )
        mock_server = MagicMock()
        mock_smtp.return_value.__enter__.return_value = mock_server

        success, msg = generalized_monitor.execute_check(
            {"type": "smtp_dryrun", "target": "smtp.gmail.com"}
        )
        self.assertTrue(success)
        mock_server.ehlo.assert_called()

    def test_12_new_protocols_and_rpcs(self):
        """Verify the new natively supported sub-protocols (UDP, HTTP3, XML-RPC, JSON-RPC, native Redis, native RabbitMQ)."""
        mock_which = self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.shutil.which"
        )
        mock_which.return_value = "/bin/mock"
        mock_socket = self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.socket.socket"
        )
        mock_urlopen = self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.urllib.request.urlopen"
        )
        mock_xmlrpc = self.safe_patch("xmlrpc.client.ServerProxy")
        mock_run = self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.subprocess.run"
        )

        # 1. UDP Datagram
        mock_sock_inst = MagicMock()
        mock_socket.return_value.__enter__.return_value = mock_sock_inst
        mock_sock_inst.recvfrom.return_value = (b"PONG", ("odoo", 80))
        success, msg = generalized_monitor.execute_check(
            {"type": "udp", "target": "odoo", "send": "PING", "expect": "PONG"}
        )
        self.assertTrue(success)
        mock_sock_inst.sendto.assert_called()

        # 2. HTTP/3 (QUIC)
        mock_run.return_value.returncode = 0
        mock_run.return_value.stdout = '{"status": "ok"}'
        success, msg = generalized_monitor.execute_check(
            {"type": "http3", "target": "https://example.com", "expect": "ok"}
        )
        self.assertTrue(success)
        mock_run.assert_called_with(
            ["/bin/mock", "-s", "--http3", "--", "https://example.com"],
            capture_output=True,
            text=True,
            timeout=10,
        )

        # 3. XML-RPC
        mock_proxy_inst = MagicMock()
        mock_xmlrpc.return_value = mock_proxy_inst
        mock_proxy_inst.test_method.return_value = "RPC_SUCCESS"
        success, msg = generalized_monitor.execute_check(
            {
                "type": "xmlrpc",
                "target": "http://odoo:8069/xmlrpc/2/common",
                "rpc_method": "test_method",
                "rpc_params": "[1, 2]",
                "expect": "RPC_SUCCESS",
            }
        )
        self.assertTrue(success)
        mock_proxy_inst.test_method.assert_called_with(1, 2)

        # 4. JSON-RPC
        mock_resp = MagicMock()
        mock_resp.status = 200
        mock_resp.read.return_value = b'{"result": "JSON_SUCCESS"}'
        mock_urlopen.return_value.__enter__.return_value = mock_resp
        success, msg = generalized_monitor.execute_check(
            {
                "type": "jsonrpc",
                "target": "http://odoo:8069/jsonrpc",
                "rpc_method": "test_json",
                "expect": "JSON_SUCCESS",
            }
        )
        self.assertTrue(success)

        # 5. Native Redis (via library)
        mock_redis_lib = self.safe_patch("redis.Redis")
        mock_redis_inst = MagicMock()
        mock_redis_lib.return_value = mock_redis_inst
        mock_redis_inst.ping.return_value = True
        success, msg = generalized_monitor.execute_check(
            {"type": "redis", "target": "redis"}
        )
        self.assertTrue(success)
        mock_redis_inst.ping.assert_called_once()

        # 6. Native RabbitMQ: a real AMQP connection (authenticate, open a channel, close both cleanly), here against a
        # mocked pika.BlockingConnection. The fake-broker and real-broker coverage is in test_amqp_check.py.
        mock_blocking = self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.pika.BlockingConnection"
        )
        mock_blocking.return_value.is_open = False
        success, msg = generalized_monitor.execute_check(
            {"type": "rabbitmq", "target": "rabbitmq", "user": "u", "password": "p"}
        )
        self.assertTrue(success, msg)
        mock_blocking.return_value.channel.assert_called_once()
        mock_blocking.return_value.channel.return_value.close.assert_called_once()
        mock_blocking.return_value.close.assert_called_once()

    def test_13_additional_facilities(self):
        """Verify ICMP, Docker, Memcached, SSH, and Systemd checks."""
        mock_which = self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.shutil.which"
        )
        mock_which.return_value = "/bin/mock"
        mock_run = self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.subprocess.run"
        )
        mock_conn = self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.socket.create_connection"
        )

        # ICMP
        mock_run.return_value.returncode = 0
        success, msg = generalized_monitor.execute_check(
            {"type": "icmp", "target": "8.8.8.8"}
        )
        self.assertTrue(success)

        # Docker
        mock_run.reset_mock()
        mock_run.return_value.returncode = 0
        mock_run.return_value.stdout = "true\n"
        success, msg = generalized_monitor.execute_check(
            {"type": "docker", "target": "odoo_container"}
        )
        self.assertTrue(success)
        # Verify docker inspect call
        docker_call = [
            call
            for call in mock_run.call_args_list
            if "/bin/mock" in call[0][0] and "inspect" in call[0][0]
        ]
        self.assertTrue(docker_call, "Docker call not found")

        # Systemd
        mock_run.return_value.returncode = 0
        mock_run.return_value.stdout = "active\n"
        success, msg = generalized_monitor.execute_check(
            {"type": "systemd", "target": "nginx"}
        )
        self.assertTrue(success)

        # Systemd Wildcard (Failed Services)
        mock_run.return_value.returncode = 0
        mock_run.return_value.stdout = (
            "bad.service loaded failed failed\nignored.service loaded failed failed\n"
        )
        success, msg = generalized_monitor.execute_check(
            {"type": "systemd", "target": "*", "ignored_services": "ignored.service"}
        )
        self.assertFalse(success)
        self.assertIn("bad.service", msg)
        self.assertNotIn("ignored.service", msg)

        # Memcached
        mock_sock = MagicMock()
        mock_conn.return_value.__enter__.return_value = mock_sock
        mock_sock.recv.return_value = b"STAT pid 1234\r\n"
        success, msg = generalized_monitor.execute_check(
            {"type": "memcached", "target": "odoo"}
        )
        self.assertTrue(success)
        mock_sock.sendall.assert_any_call(b"stats\r\n")

        # SSH
        mock_sock.recv.return_value = b"SSH-2.0-OpenSSH_8.4p1 Debian-5+deb11u1\r\n"
        success, msg = generalized_monitor.execute_check(
            {"type": "ssh", "target": "odoo"}
        )
        self.assertTrue(success)

        # Heartbeat
        mock_client = MagicMock()
        mock_client.execute.return_value = True
        success, msg = generalized_monitor.execute_check(
            {"type": "heartbeat", "uuid": "1234", "interval": 60}, client=mock_client
        )
        self.assertTrue(success)
        mock_client.execute.assert_called_with(
            "pager.check", "check_heartbeat_rpc", hb_uuid="1234", interval_sec=60
        )

    def test_14_nagios_checks(self):
        """Verify Nagios-style checks: load, ftp, imap, pop3, mysql, snmp."""
        mock_load = self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.os.getloadavg"
        )
        mock_load.return_value = (1.5, 1.0, 0.5)

        # Load
        success, msg = generalized_monitor.execute_check(
            {"type": "load", "critical": 1}
        )
        self.assertFalse(success, msg)
        self.assertIn("exceeds", msg)

        success, msg = generalized_monitor.execute_check(
            {"type": "load", "critical": 5}
        )
        self.assertTrue(success, msg)

        # FTP
        mock_ftp = self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.ftplib.FTP"
        )
        mock_inst = MagicMock()
        mock_ftp.return_value.__enter__.return_value = mock_inst
        success, msg = generalized_monitor.execute_check(
            {"type": "ftp", "target": "odoo"}
        )
        self.assertTrue(success, msg)
        mock_inst.login.assert_called()

        # IMAP
        mock_imap = self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.imaplib.IMAP4"
        )
        mock_inst = MagicMock()
        mock_imap.return_value = mock_inst
        success, msg = generalized_monitor.execute_check(
            {"type": "imap", "target": "odoo"}
        )
        self.assertTrue(success, msg)
        mock_inst.logout.assert_called()

        # POP3
        mock_pop3 = self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.poplib.POP3"
        )
        mock_inst = MagicMock()
        mock_pop3.return_value = mock_inst
        success, msg = generalized_monitor.execute_check(
            {"type": "pop3", "target": "odoo"}
        )
        self.assertTrue(success, msg)
        mock_inst.quit.assert_called()

        # MySQL / MariaDB
        mock_pymysql = self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.pymysql"
        )
        mock_conn = MagicMock()
        mock_pymysql.connect.return_value = mock_conn
        mock_cur = MagicMock()
        mock_conn.cursor.return_value.__enter__.return_value = mock_cur
        mock_cur.fetchone.return_value = [1]
        success, msg = generalized_monitor.execute_check(
            {"type": "mysql", "target": "odoo"}
        )
        self.assertTrue(success, msg)
        mock_cur.execute.assert_called_with("SELECT 1;")

        # LDAP (Fallback)
        mock_ldap3 = self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.ldap3"
        )
        mock_inst = MagicMock()
        mock_ldap3.Server.return_value = MagicMock()
        mock_ldap3.Connection.return_value = mock_inst
        success, msg = generalized_monitor.execute_check(
            {"type": "ldap", "target": "odoo"}
        )
        self.assertTrue(success, msg)
        mock_inst.unbind.assert_called()

        # NTP (Fallback)
        mock_ntplib = self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.ntplib"
        )
        mock_inst = MagicMock()
        mock_ntplib.NTPClient.return_value = mock_inst
        mock_inst.request.return_value.offset = 0.1
        success, msg = generalized_monitor.execute_check(
            {"type": "ntp", "target": "odoo"}
        )
        self.assertTrue(success, msg)

        # SNMP
        mock_which_snmp = self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.shutil.which"
        )
        mock_which_snmp.return_value = "/bin/mock"
        mock_run_snmp = self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.subprocess.run"
        )

        mock_run_snmp.return_value = MagicMock(
            returncode=0, stdout="Timeout", stderr=""
        )
        success, msg = generalized_monitor.execute_check(
            {
                "type": "snmp",
                "target": "odoo",
                "snmp_oid": "1.3.6",
                "expect": "OK",
            }
        )
        self.assertFalse(success, msg)

        mock_run_snmp.return_value = MagicMock(returncode=0, stdout="OK", stderr="")
        success, msg = generalized_monitor.execute_check(
            {
                "type": "snmp",
                "target": "odoo",
                "snmp_oid": "1.3.6",
                "expect": "OK",
            }
        )
        self.assertTrue(success, msg)

    def test_15_synthetic_spool_reads(self):
        # Tests [@ANCHOR: daemon_main_loop]
        """Verify generalized_monitor correctly reads the airgapped synthetic spool JSON."""
        mock_exists = self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.os.path.exists"
        )
        mock_mtime = self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.os.path.getmtime"
        )
        mock_open = self.safe_patch("builtins.open")

        mock_exists.return_value = True
        mock_mtime.return_value = time.time() - 10  # Fresh

        mock_open.return_value.__enter__.return_value.read.return_value = json.dumps(
            {
                "My Playwright": {"success": True, "error": ""},
                "My Bash": {"success": False, "error": "Segfault"},
            }
        )

        # Success Match
        success, msg = generalized_monitor.execute_check(
            {"type": "playwright", "name": "My Playwright", "interval": 60}
        )
        self.assertTrue(success)

        # Failure Match
        success, msg = generalized_monitor.execute_check(
            {"type": "bash", "name": "My Bash", "interval": 60}
        )
        self.assertFalse(success)
        self.assertIn("Segfault", msg)

        # Stale Spool File
        mock_mtime.return_value = time.time() - 1000  # Stale
        success, msg = generalized_monitor.execute_check(
            {"type": "executable", "name": "My Bash", "interval": 60}
        )
        self.assertFalse(success)
        self.assertIn("stale", msg)

    def test_16_is_in_maintenance(self):
        # Tests [@ANCHOR: pager_duty:is_in_maintenance]
        now = datetime.datetime.utcnow()
        past = (now - datetime.timedelta(hours=1)).strftime("%Y-%m-%d %H:%M:%S")
        future = (now + datetime.timedelta(hours=1)).strftime("%Y-%m-%d %H:%M:%S")
        self.assertTrue(
            generalized_monitor.is_in_maintenance(
                {"maint_start": past, "maint_end": future}
            ),
            "A check whose maintenance window brackets 'now' must be suppressed.",
        )
        self.assertFalse(
            generalized_monitor.is_in_maintenance({"maint_start": past, "maint_end": past}),
            "An already-lapsed maintenance window must not suppress the check.",
        )
        self.assertFalse(
            generalized_monitor.is_in_maintenance({}),
            "No maintenance window configured at all must not suppress the check.",
        )
        self.assertFalse(
            generalized_monitor.is_in_maintenance({"maint_start": "not-a-date", "maint_end": future}),
            "[!] DIAGNOSTIC FOR AI: an unparseable maintenance timestamp must fail safe (not suppressed), not crash.",
        )

    def test_17_auto_resolve_calls_the_rpc_and_survives_a_failure(self):
        # Tests [@ANCHOR: pager_duty:auto_resolve]
        mock_client = MagicMock()
        generalized_monitor.auto_resolve(mock_client, "My Check", website_id=5)
        mock_client.execute.assert_called_once_with(
            "pager.incident",
            "auto_resolve_incidents",
            source="My Check",
            context={"website_id": 5},
        )

        # Must not raise even when the RPC itself fails.
        mock_client.execute.side_effect = Exception("RPC down")
        generalized_monitor.auto_resolve(mock_client, "My Check")

    def test_18_odoo_client_execute_posts_json2_and_parses_the_response(self):
        # Tests [@ANCHOR: pager_duty:odoo_client_init]

        # Tests [@ANCHOR: pager_duty:odoo_client_execute]
        mock_response = MagicMock()
        mock_response.read.return_value = json.dumps({"result": 42}).encode("utf-8")
        mock_urlopen = self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor._OPENER.open"
        )
        mock_urlopen.return_value.__enter__.return_value = mock_response

        client = generalized_monitor.OdooClient(
            "http://odoo:8069/", "test_db", "pager_service_internal", "secret-pass"
        )
        self.assertEqual(client.url, "http://odoo:8069")
        self.assertEqual(client.headers["Authorization"], "bearer secret-pass")
        self.assertEqual(client.headers["X-Odoo-Database"], "test_db")

        result = client.execute("pager.check", "check_heartbeat_rpc", hb_uuid="x", interval_sec=60)
        self.assertEqual(result, {"result": 42})
        called_req = mock_urlopen.call_args[0][0]
        self.assertEqual(
            called_req.full_url, "http://odoo:8069/json/2/pager.check/check_heartbeat_rpc"
        )

    def test_18b_malformed_webhook_url_is_not_written_to_the_log(self):
        # Tests [@ANCHOR: daemon_report_incident]
        secret_url = "hooks.example.invalid/SECRETTOKEN123"  # no scheme: urllib raises ValueError quoting it
        self.addCleanup(os.environ.pop, "PAGER_WEBHOOK_URL", None)
        os.environ["PAGER_WEBHOOK_URL"] = secret_url
        self.safe_patch("odoo.addons.pager_duty.daemon.generalized_monitor.outbound_due", return_value=True)
        self.safe_patch("odoo.addons.pager_duty.daemon.generalized_monitor.outbound_failed")
        self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.pagerduty_maintenance.read_flag",
            return_value={"state": "off"},
        )
        with self.assertLogs(generalized_monitor.logger, level="WARNING") as logs:
            generalized_monitor.report(MagicMock(), "src", "msg")
        text = "\n".join(logs.output)
        self.assertIn("Webhook dispatch failed", text)
        self.assertNotIn("SECRETTOKEN123", text)

    def test_19_get_odoo_client_reads_env_and_falls_back_to_odoo_db(self):
        # Tests [@ANCHOR: pager_duty:get_odoo_client]
        orig_env = dict(os.environ)
        os.environ.update(
            {
                "ODOO_URL": "http://odoo-test:8069",
                "ODOO_DB": "my_test_db",
                "ODOO_USER": "test_user",
                "ODOO_PASSWORD": "test_pass",
            }
        )
        try:
            client = generalized_monitor.get_odoo_client(generalized_monitor.logger, {})
            self.assertIsNotNone(client)
            self.assertEqual(client.url, "http://odoo-test:8069")
            self.assertEqual(client.db, "my_test_db")
        finally:
            os.environ.clear()
            os.environ.update(orig_env)

    def test_20_polling_thread_runs_one_real_cycle_then_exits(self):
        # Tests [@ANCHOR: pager_duty:polling_thread]

        class _StopLoop(Exception):
            pass

        self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.time.sleep",
            side_effect=_StopLoop,
        )
        mock_client = MagicMock()
        mock_client.execute.return_value = True
        check = {
            "id": 99,
            "name": "Polling Thread Test Check",
            "type": "system",
            "target": "memory",
            "interval": 1,
        }
        with self.assertRaises(_StopLoop):
            generalized_monitor.polling_thread(mock_client, check)
        # The startup jitter sleep is the very first call to time.sleep()
        # this function makes -- reaching it proves the real first-pass
        # execute_check()/status-report logic above it already ran.
        self.assertIn(99, generalized_monitor.THREAD_HEARTBEATS)
        self.assertEqual(generalized_monitor.THREAD_NAMES[99], "Polling Thread Test Check")

    # [@ANCHOR: test_20b_two_checks_with_the_same_name_on_different_websites_get_distinct_daemon_state]
    def test_20b_two_checks_with_the_same_name_on_different_websites_get_distinct_daemon_state(self):
        # Tests [@ANCHOR: pager_duty:check_key]
        # A check name is unique only per website, so two websites can each have "Disk". Keyed by name they shared one
        # heartbeat, one timeout and one failing flag.
        website_a = {"id": 11, "name": "Disk", "website_id": 1, "type": "system", "target": "disk", "interval": 60}
        website_b = {"id": 12, "name": "Disk", "website_id": 2, "type": "system", "target": "disk", "interval": 60}
        self.assertNotEqual(generalized_monitor.check_key(website_a), generalized_monitor.check_key(website_b))

        class _StopLoop(Exception):
            pass

        self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.time.sleep", side_effect=_StopLoop
        )
        client = MagicMock()
        client.execute.return_value = True
        for check in (website_a, website_b):
            with self.assertRaises(_StopLoop):
                generalized_monitor.polling_thread(client, check)
        self.assertIn(11, generalized_monitor.THREAD_HEARTBEATS)
        self.assertIn(12, generalized_monitor.THREAD_HEARTBEATS)
        self.assertNotIn("Disk", generalized_monitor.THREAD_HEARTBEATS)

    # [@ANCHOR: test_20c_a_parent_failing_on_one_website_does_not_suppress_or_clear_the_other_websites_state]
    def test_20c_a_parent_failing_on_one_website_does_not_suppress_or_clear_the_other_websites_state(self):
        # Tests [@ANCHOR: pager_duty:parent_suppresses]
        gm = generalized_monitor
        self.addCleanup(gm.FAILING_CHECKS.clear)
        self.addCleanup(gm.FAILING_NAMES.clear)
        gm.FAILING_CHECKS.clear()
        gm.FAILING_NAMES.clear()
        child_of_a = {"id": 21, "name": "Child", "parent": "Disk", "parent_id": 11}
        child_of_b = {"id": 22, "name": "Child", "parent": "Disk", "parent_id": 12}
        gm.FAILING_CHECKS.add(11)  # the Disk check on website A fails
        gm.FAILING_NAMES.add("Disk")
        self.assertTrue(gm.parent_suppresses(child_of_a))
        self.assertFalse(gm.parent_suppresses(child_of_b), "website B's Disk is healthy, so its child must still run")
        gm.FAILING_CHECKS.discard(12)  # website B's Disk passing must not clear A's failure
        self.assertTrue(gm.parent_suppresses(child_of_a))

    # [@ANCHOR: test_20d_a_config_from_before_parent_id_still_matches_the_parent_by_name]
    def test_20d_a_config_from_before_parent_id_still_matches_the_parent_by_name(self):
        # Tests [@ANCHOR: pager_duty:parent_suppresses]
        gm = generalized_monitor
        self.addCleanup(gm.FAILING_NAMES.clear)
        gm.FAILING_NAMES.clear()
        legacy_child = {"name": "Child", "parent": "Disk"}
        self.assertFalse(gm.parent_suppresses(legacy_child))
        gm.FAILING_NAMES.add("Disk")
        self.assertTrue(gm.parent_suppresses(legacy_child))
        self.assertFalse(gm.parent_suppresses({"name": "No Parent"}))
        self.assertEqual(gm.check_key({"name": "Old Format Check"}), "Old Format Check")

    def test_21_log_tail_thread_runs_one_real_cycle_then_exits(self):
        # Tests [@ANCHOR: pager_duty:log_tail_thread]

        class _StopLoop(Exception):
            pass

        self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.time.sleep",
            side_effect=_StopLoop,
        )
        mock_client = MagicMock()
        check = {
            "name": "Log Tail Test Check",
            "type": "log",
            "target": "/var/log/does-not-exist-log-tail-test.log",
            "regex": "ERROR",
            "interval": 1,
        }
        with self.assertRaises(_StopLoop):
            generalized_monitor.log_tail_thread(mock_client, check)
        self.assertIn("Log Tail Test Check", generalized_monitor.THREAD_TIMEOUTS)

    def test_21b_log_tail_thread_with_an_invalid_regex_reports_it_once_and_keeps_running(self):
        # Tests [@ANCHOR: pager_duty:log_tail_thread]
        class _StopLoop(Exception):
            pass

        with tempfile.NamedTemporaryFile("w", suffix=".log", delete=False) as log:
            log_path = log.name
        self.addCleanup(os.unlink, log_path)
        sleeps = []

        def fake_sleep(_seconds):
            sleeps.append(1)
            if len(sleeps) == 1:
                with open(log_path, "a") as handle:
                    handle.write("one line\nanother line\n")
            elif len(sleeps) > 4:
                raise _StopLoop

        self.safe_patch("odoo.addons.pager_duty.daemon.generalized_monitor.time.sleep", side_effect=fake_sleep)
        mock_report = self.safe_patch("odoo.addons.pager_duty.daemon.generalized_monitor.report")
        check = {"name": "Bad Regex Check", "type": "log", "target": log_path, "regex": "(unclosed", "interval": 1}
        with self.assertRaises(_StopLoop):
            generalized_monitor.log_tail_thread(MagicMock(), check)
        self.assertEqual(mock_report.call_count, 1)
        self.assertIn("Invalid log regex", mock_report.call_args[0][2])

    def test_22b_extract_severity_prefix_ends_at_the_end_of_the_text(self):
        # Tests [@ANCHOR: pager_duty:extract_severity_prefix]
        # The pattern now ends with \Z (DOTALL, so the message keeps any trailing newline as before).
        self.assertEqual(generalized_monitor.extract_severity_prefix("[SEVERITY:low] disk\n"), ("low", "disk\n"))

    def test_22_extract_severity_prefix(self):
        # Tests [@ANCHOR: pager_duty:extract_severity_prefix]
        """The standalone parser both polling_thread() call sites use to pull a synthetic
        script's own graduated severity back out of execute_check()'s message string."""
        severity, msg = generalized_monitor.extract_severity_prefix(
            "[SEVERITY:critical] Synthetic failure (Code 1): token expires in 1 days"
        )
        self.assertEqual(severity, "critical")
        self.assertEqual(msg, "Synthetic failure (Code 1): token expires in 1 days")

        # No prefix at all -- every check type except a graduated synthetic one, and every
        # synthetic script that predates this feature -- must fall back to the same "high"
        # every failing check has always paged at, with the message completely untouched.
        severity, msg = generalized_monitor.extract_severity_prefix("plain failure message")
        self.assertEqual(severity, "high")
        self.assertEqual(msg, "plain failure message")

    def test_23_synthetic_check_extracts_graduated_severity_from_stderr(self):
        # Tests [@ANCHOR: daemon_verify_dependencies]
        """A synthetic script's own SEVERITY: line on stderr (check_github_pat_expiry.py's own
        convention) must survive execute_check() as a "[SEVERITY:xxx]" prefix on the returned
        message, and a script that never prints one must be completely unaffected."""
        mock_run = self.safe_patch(
            "odoo.addons.pager_duty.daemon.generalized_monitor.subprocess.run"
        )

        mock_run.return_value.returncode = 1
        mock_run.return_value.stderr = "SEVERITY:critical\nGitHub PAT expires in 1 days (...)"
        success, msg = generalized_monitor.execute_check(
            {"type": "synthetic", "script": "/bin/false"}
        )
        self.assertFalse(success)
        self.assertTrue(msg.startswith("[SEVERITY:critical] "))

        # A plain failure with no SEVERITY marker (check_cloudflare_token_expiry.py's own
        # existing shape, and every synthetic script written before this feature existed) must
        # come back with no prefix at all, so extract_severity_prefix() falls back to "high".
        mock_run.return_value.stderr = "Cloudflare API token expires in 5 days (...)"
        success, msg = generalized_monitor.execute_check(
            {"type": "synthetic", "script": "/bin/false"}
        )
        self.assertFalse(success)
        self.assertFalse(msg.startswith("[SEVERITY:"))

    def test_resolve_config_path_prefers_an_explicit_file_then_the_system_directory_then_the_daemon_directory(self):
        # Tests [@ANCHOR: pager_duty:daemon_resolve_config_path]
        # The Odoo side writes to the system configuration directory once the worker can write there; the daemon must read the
        # same file, or every "Push to JSON" is reported as a success that nothing ever reads.
        beside_daemon = os.path.join(os.path.dirname(generalized_monitor.__file__), "pager_config.json")
        with tempfile.TemporaryDirectory() as system_dir:
            environ = {"PAGER_CONFIG_DIR": system_dir}
            self.assertEqual(generalized_monitor.resolve_config_path(environ), beside_daemon)
            system_file = os.path.join(system_dir, "pager_config.json")
            with open(system_file, "w", encoding="utf-8") as f:
                f.write("{}")
            self.assertEqual(generalized_monitor.resolve_config_path(environ), system_file)
            explicit = os.path.join(system_dir, "other.json")
            self.assertEqual(
                generalized_monitor.resolve_config_path({**environ, "PAGER_CONFIG_PATH": explicit}), explicit
            )


    def test_login_checks_verify_the_server_unless_loopback(self):
        # Tests [@ANCHOR: pager_duty:check_tls_context]
        for target in ("mail.example.com", "203.0.113.5", "::2"):
            ctx = generalized_monitor.check_tls_context(target)
            self.assertEqual(ctx.verify_mode, ssl.CERT_REQUIRED, target)
            self.assertTrue(ctx.check_hostname, target)
        for target in ("127.0.0.1", "::1", "localhost"):  # burn-ignore-self-hosted-server: loopback is the case under test
            ctx = generalized_monitor.check_tls_context(target)
            self.assertEqual(ctx.verify_mode, ssl.CERT_NONE, target)

    def test_smtp_dryrun_and_ssl_ports_pass_the_verifying_context(self):
        # Tests [@ANCHOR: pager_duty:check_tls_context]
        mock_smtp = self.safe_patch("odoo.addons.pager_duty.daemon.generalized_monitor.smtplib.SMTP")
        server = mock_smtp.return_value.__enter__.return_value
        ok, msg = generalized_monitor.execute_check({"type": "smtp_dryrun", "target": "mail.example.com"})
        self.assertTrue(ok, msg)
        self.assertEqual(server.starttls.call_args.kwargs["context"].verify_mode, ssl.CERT_REQUIRED)
        mock_imap = self.safe_patch("odoo.addons.pager_duty.daemon.generalized_monitor.imaplib.IMAP4_SSL")
        generalized_monitor.execute_check({"type": "imap", "target": "mail.example.com", "port": 993})
        self.assertEqual(mock_imap.call_args.kwargs["ssl_context"].verify_mode, ssl.CERT_REQUIRED)
        mock_pop = self.safe_patch("odoo.addons.pager_duty.daemon.generalized_monitor.poplib.POP3_SSL")
        generalized_monitor.execute_check({"type": "pop3", "target": "mail.example.com", "port": 995})
        self.assertEqual(mock_pop.call_args.kwargs["context"].verify_mode, ssl.CERT_REQUIRED)
