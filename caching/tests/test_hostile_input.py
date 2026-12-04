# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Hostile requests to the caching routes (service worker, manifest, offline page): wrong methods, junk queries and headers, raw bodies.
Whatever arrives, the answer is never a 5xx and never carries a traceback."""
from odoo.addons.zero_sudo.tests.common import HamsHttpCase
from odoo.tests.common import tagged

QUERIES = ("", "?%00=1", "?a=" + "x" * 50000, "?a=1&a=2&a[]=3", "?" + "a=1&" * 3000, "?v=" + "9" * 400, "?%FF=%FF")


@tagged("post_install", "-at_install", "caching")
class TestHostileCachingRoutes(HamsHttpCase):
    # Tests [@ANCHOR: COMM_caching_sw_serve_route]

    def _check(self, response, label):
        self.assertLess(response.status_code, 500, f"{label} answered {response.status_code}")
        self.assertNotIn("Traceback", response.text, label)

    def test_every_route_survives_hostile_queries_methods_and_bodies(self):
        for login in (None, "admin"):
            if login:
                self.authenticate(login, login)
            else:
                self.authenticate(None, None)
            for path in ("/sw.js", "/manifest.json", "/offline", "/sw.js/", "/manifest.json/x", "/offline/%00", "/sw.js%00", "/offline/" + "9" * 400):
                for query in QUERIES:
                    for method in ("GET", "POST", "PUT", "DELETE", "PATCH", "OPTIONS", "HEAD"):
                        with self.subTest(login=login, path=path[:30], query=query[:12], method=method):
                            response = self.url_open(path + query, data=None if method in ("GET", "HEAD") else b"\x00" * 500, method=method,
                                                     headers={"Content-Type": "application/json", "Accept-Language": "\x00" * 0 + "x" * 5000, "Cookie": "session_id=\x7f" + "a" * 300},
                                                     allow_redirects=False, timeout=60)
                            self._check(response, f"{method} {path[:30]}{query[:12]} as {login}")
