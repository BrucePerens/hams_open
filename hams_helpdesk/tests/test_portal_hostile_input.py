# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Hostile requests to the helpdesk portal routes (ticket list, detail, new, submit, close) as an anonymous caller and as portal members:
huge or junk ids and pages, junk fields, wrong methods. Never a 5xx or traceback, and a member never reads or closes another member's ticket."""
import odoo.http
from odoo.addons.zero_sudo.tests.common import HamsHttpCase
from odoo.tests import tagged

SECRET = "helpdesk-fuzz-secret-marker"
SEGMENTS = ("%00", "a%00b", "9" * 400, "0", "-1", "..", "%2e%2e", "%FF", "%E2%80%AE", "x" * 4000, "1e999", "2147483648", "9223372036854775808")
JUNK = ("", "\x00", "a\x00b", "x" * 100000, "9" * 400, "-1", "<script>alert(1)</script>", "{}", "[]", "\u202e", "é" * 5000)


@tagged("post_install", "-at_install", "standard")
class TestHostilePortalRoutes(HamsHttpCase):
    # Tests [@ANCHOR: hams_helpdesk:portal_my_tickets]
    # Tests [@ANCHOR: hams_helpdesk:COMM_portal_ticket_detail]
    # Tests [@ANCHOR: hams_helpdesk:COMM_portal_ticket_close]
    # Tests [@ANCHOR: hams_helpdesk:COMM_portal_ticket_new]

    def setUp(self):
        super().setUp()
        portal = self.env.ref("base.group_portal").id
        self.owner, self.other = self.env["res.users"].create(
            [{"name": login, "login": login, "password": login, "group_ids": [(6, 0, [portal])]} for login in ("hdfuzzowner", "hdfuzzother")]
        )
        self.ticket = self.env["hams_helpdesk.ticket"].create({"name": "Hostile fuzz ticket", "description": SECRET, "partner_id": self.owner.partner_id.id})
        self.stage = self.ticket.stage
        self.env.flush_all()

    def _check(self, response, label, leaker=True):
        self.assertLess(response.status_code, 500, f"{label} answered {response.status_code}")
        self.assertNotIn("Traceback", response.text, label)
        if leaker:
            self.assertNotIn(SECRET, response.text, f"{label} leaked another member's ticket")

    def _callers(self):
        for login in (None, "hdfuzzother"):
            if login:
                self.authenticate(login, login)
            else:
                self.authenticate(None, None)
            yield login

    def test_hostile_segments_and_queries_on_every_get_route(self):
        for login in self._callers():
            paths = [f"/my/ticket/{self.ticket.id}", f"/my/ticket/{self.ticket.id}/close", "/my/tickets/new", "/my/tickets/submit", "/my/tickets"]
            for segment in SEGMENTS:
                paths += [f"/my/ticket/{segment}", f"/my/ticket/{segment}/close", f"/my/tickets/page/{segment}"]
            for query in ("", "?ticket_type=%00", "?ticket_type=" + "x" * 5000, "?error=%00", "?a=1&a=2&a[]=3", "?form[callsign]=x&form[ticket_type]=%00", "?form=x"):
                paths += [f"/my/tickets/new{query}", f"/my/tickets{query}"]
            for path in paths:
                with self.subTest(login=login, path=path[:60]):
                    self._check(self.url_open(path, allow_redirects=False, timeout=60), f"GET {path[:60]} as {login}")

    def test_posts_with_junk_fields_never_error_and_never_touch_another_members_ticket(self):
        for login in self._callers():
            token = odoo.http.Request.csrf_token(self)
            for path in ("/my/tickets/submit", f"/my/ticket/{self.ticket.id}/close", "/my/ticket/%00/close", "/my/ticket/" + "9" * 400 + "/close"):
                for value in JUNK:
                    data = {"name": value, "description": value, "callsign": value, "ticket_type": value, "csrf_token": token}
                    with self.subTest(login=login, path=path[:40], value=value[:10]):
                        self._check(self.url_open(path, data=data, method="POST", allow_redirects=False, timeout=60), f"POST {path[:40]} as {login}")
        self.ticket.invalidate_recordset()
        self.assertEqual(self.ticket.stage, self.stage)

    def test_wrong_methods_and_raw_bodies(self):
        for login in self._callers():
            for path in ("/my/tickets", f"/my/ticket/{self.ticket.id}", f"/my/ticket/{self.ticket.id}/close", "/my/tickets/new", "/my/tickets/submit"):
                for method in ("GET", "POST", "PUT", "DELETE", "PATCH", "OPTIONS"):
                    for content_type in ("application/json", "multipart/form-data; boundary=x"):
                        for body in (b"\x00" * 2000, b"{", b"[" * 50000, b"--x\r\n\r\n"):
                            with self.subTest(login=login, path=path[:40], method=method, ct=content_type):
                                response = self.url_open(path, data=body, method=method, headers={"Content-Type": content_type}, allow_redirects=False, timeout=60)
                                self._check(response, f"{method} {path[:40]} {content_type} as {login}")
