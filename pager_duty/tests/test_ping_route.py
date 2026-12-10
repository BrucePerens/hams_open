# SPDX-License-Identifier: AGPL-3.0-or-later
from odoo.tests.common import tagged
from odoo.addons.zero_sudo.tests.common import HamsHttpCase


@tagged("post_install", "-at_install")
class TestPingRoute(HamsHttpCase):
    """/api/v1/pager/ping answers a fixed JSON body to anyone, GET only."""

    def test_anonymous_get_with_query_string_answers_ok_json(self):
        # Tests [@ANCHOR: pager_duty:ping]
        self.authenticate(None, None)
        response = self.url_open("/api/v1/pager/ping?x=1&uuid=whatever")
        self.assertEqual(response.status_code, 200)
        self.assertEqual(response.headers["Content-Type"].split(";")[0], "application/json")
        self.assertEqual(response.json(), {"status": "ok"})

    def test_post_is_refused_and_writes_nothing(self):
        # Tests [@ANCHOR: pager_duty:ping]
        self.authenticate(None, None)
        checks = self.env["pager.check"].search_count([])
        for method in ("POST", "PUT", "DELETE"):
            response = self.url_open("/api/v1/pager/ping", data={"a": "b"}, method=method)
            self.assertIn(response.status_code, (404, 405), method)
        self.assertEqual(self.env["pager.check"].search_count([]), checks)

    def test_hostile_query_and_wrong_methods_are_never_a_server_error(self):
        # Tests [@ANCHOR: pager_duty:ping]
        self.authenticate(None, None)
        for query in ("x=%00", "x=" + "A" * 900, "x=99999999999999999999999&y=-1", "%E2%80%AE=%E2%80%AE", "a=1&a=2&a=%00", ""):
            response = self.url_open("/api/v1/pager/ping?" + query)
            self.assertIn(response.status_code, (200, 400), query[:40])  # 400: the framework refuses a NUL byte before the route runs
            if response.status_code == 200:
                self.assertEqual(response.json(), {"status": "ok"})
        for method in ("HEAD", "OPTIONS", "PATCH"):
            response = self.opener.request(method, self.base_url() + "/api/v1/pager/ping", allow_redirects=False)
            self.assertLess(response.status_code, 500, method)
