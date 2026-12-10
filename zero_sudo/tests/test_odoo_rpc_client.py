# -*- coding: utf-8 -*-
# This file is part of hams_open, an open source module.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""daemon/odoo_rpc_client.py against a local server, over TCP and over a Unix socket (before this only hams_rpc_guard's tests ran it)."""
import json
import os
import socketserver
import tempfile
import threading
from http.server import BaseHTTPRequestHandler

from odoo.tests.common import tagged

from odoo.addons.zero_sudo.daemon.odoo_rpc_client import OdooRpcClient, OdooRpcError, UnixHTTPConnection
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase


class _Handler(BaseHTTPRequestHandler):
    seen = []

    def log_message(self, *args):
        pass

    def address_string(self):
        return "local"

    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("Content-Length", 0)))
        type(self).seen.append((self.path, self.headers.get("Authorization"), self.headers.get("X-Odoo-Database"), json.loads(body)))
        if "refused" in self.path:
            status, data = 404, b"x" * 800
        elif "empty" in self.path:
            status, data = 200, b""
        else:
            status, data = 200, json.dumps({"count": 3}).encode()
        self.send_response(status)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


class _UnixServer(socketserver.UnixStreamServer):
    def get_request(self):
        request, _ = super().get_request()
        return request, ("local", 0)


@tagged("post_install", "-at_install")
class TestOdooRpcClient(HamsTransactionCase):

    def setUp(self):
        super().setUp()
        _Handler.seen = []
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)

    def _serve(self, server):
        thread = threading.Thread(target=server.serve_forever, kwargs={"poll_interval": 0.1}, daemon=True)  # burn-ignore-test-daemon-thread: one per test, stopped by server.shutdown in cleanup
        thread.start()
        self.addCleanup(thread.join, 5)
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)

    def _exercise(self, client, prefix=""):
        # Tests [@ANCHOR: zero_sudo:odoo_rpc_client_call]
        self.assertEqual(client.call("ham.callbook", "search_count", domain=[]), {"count": 3})
        self.assertEqual(_Handler.seen[0], (prefix + "/json/2/ham.callbook/search_count", "Bearer key", "db1", {"domain": []}))
        self.assertIsNone(client.call("ham.callbook", "empty"))
        with self.assertRaises(OdooRpcError) as caught:
            client.call("ham.callbook", "refused")
        self.assertEqual(caught.exception.status, 404)
        self.assertEqual(len(caught.exception.body), 500)
        self.assertIn("HTTP 404", str(caught.exception))

    def test_calls_over_a_unix_socket(self):
        # Tests [@ANCHOR: zero_sudo:unix_http_connection]
        # Tests [@ANCHOR: zero_sudo:unix_http_connection_connect]
        path = os.path.join(self.tmp.name, "rpc.sock")
        server = _UnixServer(path, _Handler)
        self._serve(server)
        self._exercise(OdooRpcClient("unix://" + path, "key", "db1", timeout=5))

    def test_a_missing_socket_is_an_oserror_and_the_https_connection_is_built(self):
        # Tests [@ANCHOR: zero_sudo:unix_http_connection_connect]
        # Tests [@ANCHOR: zero_sudo:odoo_rpc_client_connection]
        connection = UnixHTTPConnection(os.path.join(self.tmp.name, "none.sock"), timeout=1)
        with self.assertRaises(OSError):
            connection.connect()
        self.assertEqual(OdooRpcClient("https://example.test:8443", "k", "d")._connection().port, 8443)
        self.assertEqual(OdooRpcClient("http://example.test:8069/odoo", "k", "d")._connection().port, 8069)

    def test_a_bad_url_is_refused(self):
        # Tests [@ANCHOR: zero_sudo:odoo_rpc_client_init]
        for url in ("unix://host/run/x.sock", "unix:///", "ftp://example.test", "http://", "relative/path"):
            if url == "unix:///":
                OdooRpcClient(url, "k", "d")
                continue
            with self.assertRaises(ValueError, msg=url):
                OdooRpcClient(url, "k", "d")
