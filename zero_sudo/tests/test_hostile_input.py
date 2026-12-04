# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Hostile requests to the two login routes zero_sudo overrides (/web/login and /web/session/authenticate): NUL and huge logins,
passwords and redirects, wrong types, malformed JSON-RPC. A refusal is fine; a 5xx or a traceback is not, and no junk attempt
signs anyone in."""
import json

import odoo.http
from odoo.addons.zero_sudo.tests.common import HamsHttpCase
from odoo.tests.common import tagged

JUNK = ("", "\x00", "a\x00b", "x" * 100000, "9" * 400, "admin\x00", "admin' OR '1'='1", "{}", "[]", "‮", "é" * 5000, "../../x", "//evil.example", "javascript:alert(1)")


@tagged("post_install", "-at_install", "zero_sudo")
class TestHostileLoginRoutes(HamsHttpCase):
    # Tests [@ANCHOR: zero_sudo:COMM_web_login_interceptor]
    # Tests [@ANCHOR: zero_sudo:COMM_json_session_authenticate_interceptor]

    def _check(self, response, label):
        self.assertLess(response.status_code, 500, f"{label} answered {response.status_code}")
        self.assertNotIn("Traceback", response.text, label)

    def test_the_login_form_with_junk_credentials_and_redirects(self):
        self.authenticate(None, None)
        token = odoo.http.Request.csrf_token(self)
        for login in JUNK:
            for password in ("", "\x00", "x" * 100000, "wrong"):
                for redirect in ("", "//evil.example", "\x00", "x" * 5000, "javascript:alert(1)"):
                    with self.subTest(login=login[:10], password=password[:6], redirect=redirect[:10]):
                        response = self.url_open("/web/login", data={"login": login, "password": password, "redirect": redirect, "csrf_token": token},
                                                 method="POST", allow_redirects=False, timeout=60)
                        self._check(response, f"POST /web/login login={login[:10]!r}")
                        self.assertNotIn("evil.example", response.headers.get("Location", ""))
        for query in ("?redirect=//evil.example", "?redirect=%00", "?login=%00", "?a=1&a=2&a[]=3", "?redirect=" + "x" * 50000, "?error=%00"):
            self._check(self.url_open("/web/login" + query, allow_redirects=False, timeout=60), f"GET /web/login{query[:20]}")

    def test_the_json_authenticate_route_with_malformed_bodies(self):
        self.authenticate(None, None)
        bodies = [b"", b"\x00", b"{", b"[" * 50000, b"null", b"[]", b'"x"', b"1", b'{"params": null}', b'{"params": []}', b'{"params": {}}', b'{"params": "x"}',
                  json.dumps({"jsonrpc": "2.0", "id": 1, "method": "call", "params": {"db": "\x00", "login": "\x00", "password": "\x00"}}).encode(),
                  json.dumps({"jsonrpc": "2.0", "id": {"a": 1}, "params": {"db": ["x"], "login": {"a": 1}, "password": 5}}).encode(),
                  json.dumps({"params": {"db": "x" * 100000, "login": "y" * 100000, "password": "z" * 100000}}).encode(),
                  json.dumps({"params": {"login": "admin", "password": "nope", "credential": {"type": "\x00"}}}).encode()]
        for content_type in ("application/json", "text/plain", "application/x-www-form-urlencoded", ""):
            for path in ("/web/session/authenticate", "/web/session/authenticate/%00", "/web/session/get_session_info", "/web/session/check", "/web/session/destroy"):
                for body in bodies:
                    with self.subTest(path=path, ct=content_type, body=body[:15]):
                        headers = {"Content-Type": content_type} if content_type else {}
                        with self.assertNoLogs("odoo.sql_db", "ERROR"):
                            response = self.url_open(path, data=body, headers=headers, method="POST", allow_redirects=False, timeout=60)
                        self._check(response, f"POST {path} {content_type} {body[:15]!r}")
                        self.assertNotIn('"uid": 2', response.text.replace('"uid":2', '"uid": 2'))
