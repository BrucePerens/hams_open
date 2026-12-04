# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Hostile requests to the edge-cache routes (the fresh CSRF token and security.txt): wrong methods, junk queries, forged cookies and
headers. A token answer is always no-store JSON; nothing is ever a 5xx or a traceback."""
from odoo.addons.zero_sudo.tests.common import HamsHttpCase
from odoo.tests.common import tagged


@tagged("post_install", "-at_install", "edge_cache")
class TestHostileEdgeCacheRoutes(HamsHttpCase):
    # Tests [@ANCHOR: COMM_cloudflare_csrf_token_route]
    # Tests [@ANCHOR: COMM_security_txt_route]

    def test_every_route_survives_hostile_requests(self):
        cookies = ("", "session_id=" + "a" * 5000, "session_id=\x00", "session_id=%00; session_id=x", "cf_clearance=" + "z" * 4000)
        for path in ("/cloudflare/csrf_token", "/.well-known/security.txt", "/.well-known/security.txt/", "/cloudflare/csrf_token/%00",
                     "/cloudflare/csrf_token?a=" + "x" * 50000, "/.well-known/security.txt?%00=1", "/cloudflare/csrf_token" + "/.." * 50):
            for method in ("GET", "POST", "PUT", "DELETE", "PATCH", "OPTIONS", "HEAD"):
                for cookie in cookies:
                    with self.subTest(path=path[:40], method=method, cookie=cookie[:12]):
                        headers = {"Content-Type": "application/json", "X-Forwarded-For": "\x00" * 0 + "9" * 3000}
                        if cookie:
                            headers["Cookie"] = cookie
                        response = self.url_open(path, data=None if method in ("GET", "HEAD") else b"{", method=method, headers=headers, allow_redirects=False, timeout=60)
                        self.assertLess(response.status_code, 500, f"{method} {path[:40]} answered {response.status_code}")
                        self.assertNotIn("Traceback", response.text)

    def test_the_token_answer_is_never_cacheable_json(self):
        response = self.url_open("/cloudflare/csrf_token")
        self.assertEqual(response.status_code, 200)
        self.assertEqual(response.headers["Cache-Control"], "no-store")
        self.assertTrue(response.json()["csrf_token"])
