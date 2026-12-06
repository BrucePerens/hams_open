# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
"""/cloudflare/csrf_token hands a token to whoever asks, only on GET, never cached, and the token is the caller's own."""
from odoo.tests.common import Opener, tagged
from odoo.addons.zero_sudo.tests.common import HamsHttpCase


@tagged("post_install", "-at_install")
class TestCsrfTokenRoute(HamsHttpCase):
    # Tests [@ANCHOR: COMM_cloudflare_csrf_token_route]
    def test_only_get_is_answered(self):
        for method in ("POST", "PUT", "DELETE"):
            with self.subTest(method=method):
                response = self.url_open("/cloudflare/csrf_token", data={"a": "b"}, method=method)
                self.assertIn(response.status_code, (400, 403, 404, 405))
                self.assertNotIn("csrf_token", response.text)

    # Tests [@ANCHOR: COMM_cloudflare_csrf_token_route]
    def test_the_token_is_json_never_cached_and_ignores_the_query(self):
        for query in ("", "?csrf_token=attacker", "?a=" + "x" * 5000, "?%7B%FF=1&=&&"):
            with self.subTest(query=query[:20]):
                response = self.url_open("/cloudflare/csrf_token" + query)
                self.assertEqual(response.status_code, 200)
                self.assertTrue(response.headers["Content-Type"].startswith("application/json"))
                self.assertIn("no-store", response.headers["Cache-Control"])
                token = response.json()["csrf_token"]
                self.assertTrue(token)
                self.assertNotIn("attacker", token)

    # Tests [@ANCHOR: COMM_cloudflare_csrf_token_route]
    def test_a_nul_byte_in_the_query_is_never_a_server_error(self):
        # hams_base's ir_http refuses NUL in a query with 400 before any route runs; without hams_base (this module alone,
        # as in open source) the route ignores the query and answers 200. Either is right; a 5xx is not.
        response = self.url_open("/cloudflare/csrf_token?%00=1")
        self.assertIn(response.status_code, (200, 400))
        if response.status_code == 200:
            self.assertTrue(response.json()["csrf_token"])

    # Tests [@ANCHOR: COMM_cloudflare_csrf_token_route]
    def test_each_visitor_gets_a_token_of_their_own_session(self):
        first = self.url_open("/cloudflare/csrf_token").json()["csrf_token"]
        self.opener = Opener(self)
        second = self.url_open("/cloudflare/csrf_token").json()["csrf_token"]
        self.assertNotEqual(first, second)
        # The first visitor's token is not valid for the second visitor's session.
        self.assertEqual(self.url_open("/website/form", data={"csrf_token": first}).status_code, 400)
        self.assertEqual(self.url_open("/website/form", data={"csrf_token": second}).status_code, 200)
