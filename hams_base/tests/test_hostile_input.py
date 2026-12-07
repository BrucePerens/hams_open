# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Hostile requests to the hams_base routes (email policy page, unsubscribe page and lockout, and the database-manager lockdown):
junk queries, wrong methods, raw bodies, as an anonymous caller and as a portal member. Never a 5xx or a traceback; the database
manager routes never answer 200."""
import odoo.http
from odoo.addons.zero_sudo.tests.common import HamsHttpCase
from odoo.tests.common import tagged

DB_PATHS = ("/web/database/selector", "/web/database/manager", "/web/database/create", "/web/database/duplicate", "/web/database/drop",
            "/web/database/backup", "/web/database/restore", "/web/database/change_password", "/web/database/list")


@tagged("post_install", "-at_install", "hams_base")
class TestHostileHamsBaseRoutes(HamsHttpCase):
    # Tests [@ANCHOR: hams_base:COMM_unsubscribe_page_route]
    # Tests [@ANCHOR: hams_base:COMM_unsubscribe_lockout_route]
    # Tests [@ANCHOR: hams_base:database_lockdown_refuse]

    def setUp(self):
        super().setUp()
        self.env["res.users"].create(
            {"name": "Portal Fuzz", "login": "portalfuzz", "email": "portalfuzz@example.com", "group_ids": [(6, 0, [self.env.ref("base.group_portal").id])]}
        )

    def _callers(self):
        for login in (None, "portalfuzz"):
            if login:
                self.authenticate(login, login)
            else:
                self.authenticate(None, None)
            yield login

    def test_pages_survive_hostile_queries_and_methods(self):
        for login in self._callers():
            for path in ("/email-policy", "/unsubscribe", "/email-policy/%00", "/unsubscribe/" + "9" * 400, "/unsubscribe?email=%00", "/unsubscribe?a=" + "x" * 50000,
                         "/unsubscribe?a=1&a=2&a[]=3", "/email-policy/../x", "/unsubscribe/lockout/%00"):
                for method in ("GET", "POST", "PUT", "DELETE", "OPTIONS", "HEAD"):
                    if login == "portalfuzz" and path == "/unsubscribe/lockout" and method == "POST":
                        continue
                    with self.subTest(login=login, path=path[:40], method=method):
                        response = self.url_open(path, data=None if method in ("GET", "HEAD") else b"\x00" * 500, method=method,
                                                 headers={"Content-Type": "application/json"}, allow_redirects=False, timeout=60)
                        self.assertLess(response.status_code, 500, f"{method} {path[:40]} as {login} answered {response.status_code}")
                        self.assertNotIn("Traceback", response.text)

    def test_the_lockout_post_with_junk_fields_never_errors(self):
        # The last request of the test: for a signed-in member the lockout really deactivates that member.
        for login in self._callers():
            token = odoo.http.Request.csrf_token(self)
            response = self.url_open("/unsubscribe/lockout", data={"csrf_token": token, "\x00": "\x00", "a[]": "1", "x": "y" * 100000}, method="POST",
                                     allow_redirects=False, timeout=60)
            self.assertLess(response.status_code, 500, f"lockout as {login}")
            self.assertNotIn("Traceback", response.text)

    def test_the_database_manager_routes_refuse_every_caller(self):
        for login in self._callers():
            for path in DB_PATHS:
                for method in ("GET", "POST"):
                    for data in (None, {"master_pwd": "\x00", "name": "x" * 5000, "backup_format": "zip", "db": "../../x"}):
                        with self.subTest(login=login, path=path, method=method):
                            response = self.url_open(path, data=data if method == "POST" else None, method=method, allow_redirects=False, timeout=60)
                            self.assertLess(response.status_code, 500, f"{method} {path} as {login} answered {response.status_code}")
                            self.assertNotEqual(response.status_code, 200, f"{method} {path} as {login} answered")
