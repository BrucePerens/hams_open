# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
"""The /my/ticket pages need a login: a visitor is sent to the login page and nothing is created or closed; a member's
own pages still answer, and GET on the POST-only routes is refused."""
import re

from odoo.addons.zero_sudo.tests.common import HamsHttpCase
from odoo.tests.common import tagged


@tagged("post_install", "-at_install")
class TestPortalAnonymousRoutes(HamsHttpCase):
    def setUp(self):
        super().setUp()
        portal = self.env.ref("base.group_portal")
        self.member = self.env["res.users"].create(
            {"name": "Anon Route Member", "login": "helpdesk_anon_member", "password": "helpdesk_anon_member",
             "group_ids": [(6, 0, [portal.id])]}
        )
        self.ticket = self.env["hams_helpdesk.ticket"].create(
            {"name": "Anon Route Ticket", "description": "<p>x</p>", "partner_id": self.member.partner_id.id}
        )

    def _assert_login_redirect(self, response):
        self.assertEqual(response.status_code, 303, response.text[:200])
        self.assertIn("/web/login", response.headers["Location"])
        self.assertNotIn("Anon Route Ticket", response.text)

    # Tests [@ANCHOR: hams_helpdesk:portal_my_tickets]
    # Tests [@ANCHOR: hams_helpdesk:COMM_portal_ticket_detail]
    # Tests [@ANCHOR: hams_helpdesk:COMM_portal_ticket_new]
    def test_a_visitor_is_sent_to_login_from_every_ticket_page(self):
        for path in ("/my/tickets", "/my/tickets/page/1", "/my/tickets/new", "/my/ticket/%s" % self.ticket.id,
                     "/my/tickets/new?ticket_type=general&error=%3Cb%3Ex%3C/b%3E"):
            with self.subTest(path=path):
                self._assert_login_redirect(self.url_open(path, allow_redirects=False))

    # Tests [@ANCHOR: hams_helpdesk:COMM_portal_ticket_close]
    # Tests [@ANCHOR: hams_helpdesk:COMM_portal_ticket_new]
    def test_a_visitor_cannot_close_or_open_a_ticket(self):
        before = self.env["hams_helpdesk.ticket"].search_count([])
        # A visitor's page carries a CSRF token too, so the refusal tested here is the login one, not the CSRF one.
        csrf = re.search(r'name="csrf_token"\s+value="([^"]+)"', self.url_open("/web/login").text).group(1)
        closed = self.url_open("/my/ticket/%s/close" % self.ticket.id, data={"csrf_token": csrf}, allow_redirects=False)
        self.assertNotEqual(closed.status_code, 200)
        self.ticket.invalidate_recordset()
        self.assertNotEqual(self.ticket.stage, "closed")
        submitted = self.url_open("/my/tickets/submit", data={"csrf_token": csrf, "name": "Visitor ticket", "description": "d"},
                                  allow_redirects=False)
        self.assertNotEqual(submitted.status_code, 200)
        self.assertEqual(self.env["hams_helpdesk.ticket"].search_count([]), before)

    # Tests [@ANCHOR: hams_helpdesk:COMM_portal_ticket_close]
    def test_get_on_the_post_only_ticket_routes_is_refused(self):
        self.authenticate("helpdesk_anon_member", "helpdesk_anon_member")
        for path in ("/my/ticket/%s/close" % self.ticket.id, "/my/tickets/submit"):
            with self.subTest(path=path):
                self.assertEqual(self.url_open(path, allow_redirects=False).status_code, 405)
        self.ticket.invalidate_recordset()
        self.assertNotEqual(self.ticket.stage, "closed")

    # Tests [@ANCHOR: hams_helpdesk:COMM_portal_ticket_new]
    def test_the_new_ticket_page_shows_an_error_as_text_and_offers_no_withheld_type(self):
        self.authenticate("helpdesk_anon_member", "helpdesk_anon_member")
        page = self.url_open("/my/tickets/new?error=%3Cscript%3Ealert(1)%3C/script%3E&ticket_type=server_exception")
        self.assertEqual(page.status_code, 200)
        self.assertNotIn("<script>alert(1)</script>", page.text)
        self.assertNotIn('value="server_exception"', page.text)
        self.assertIn('name="name"', page.text)
