# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
# -*- coding: utf-8 -*-
"""The emails to staff about a ticket carry its subject, sender and whole text, so the link need not be opened to learn what it is."""
from markupsafe import Markup

from odoo.tests.common import tagged
from odoo.tools import html2plaintext
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase

MARKETING = (
    "<table><tr><td><table><tr><td> Dear Exhibitors, <br>We offer hotels for <strong>WHX Miami 2027</strong>. "
    '<a href="http://url.example.com/click?a=1"><strong>Book Now</strong></a><br><strong>Kind regards,</strong>'
    "</td></tr></table></td></tr></table>"
)
HOSTILE = (
    '<p>Hello</p><script>alert(1)</script><img src="http://track.example/p.gif" onerror="alert(2)">'
    '<a href="javascript:alert(3)" onclick="alert(4)">click</a><iframe src="http://evil.example"></iframe>'
)


@tagged("post_install", "-at_install", "standard")
class TestTicketEmailFullText(HamsTransactionCase):
    def _inbound(self, subject, body, sender, message_id):
        assignee = self.env.ref("base.user_admin")
        return self.env["hams_helpdesk.ticket"].message_new(
            {"subject": subject, "body": Markup(body), "email_from": sender, "message_id": message_id},
            {"user_id": assignee.id, "stage": "new"},
        )

    def _notice(self, ticket):
        return self.env["mail.message"].search(
            [("res_id", "=", ticket.id), ("model", "=", "hams_helpdesk.ticket"), ("body", "ilike", "assigned to you")], limit=1
        )

    def test_01_inbound_mail_becomes_the_problem_text_and_the_assignment_email_carries_it(self):
        # Tests [@ANCHOR: hams_helpdesk:message_new_description]
        # Tests [@ANCHOR: hams_helpdesk:ticket_text_for_email]
        # Tests [@ANCHOR: hams_helpdesk:ticket_requester_text]
        # Tests [@ANCHOR: hams_helpdesk:assignment_notice_body]
        ticket = self._inbound("WHX Miami 2027", MARKETING, "Victoria <v@sender.example>", "<e1@x>")
        text = html2plaintext(self._notice(ticket).body)
        self.assertIn("Kind regards", text)
        self.assertIn("WHX Miami 2027", text)
        self.assertIn("assigned to you", text)
        self.assertIn("Subject: WHX Miami 2027", text)
        self.assertIn("v@sender.example", text)
        self.assertIn("<table>", str(self._notice(ticket).body))

    def test_02_hostile_mail_stays_inert_in_the_email(self):
        ticket = self._inbound("Hi", HOSTILE, "x@evil.example", "<e2@x>")
        body = str(self._notice(ticket).body).lower()
        for needle in ("<script", "<img", "onerror", "onclick", "javascript:", "<iframe"):
            self.assertNotIn(needle, body)
        self.assertIn("hello", body)

    def test_03_the_notice_of_a_ticket_made_by_hand_has_subject_and_sender(self):
        # Tests [@ANCHOR: hams_helpdesk:ticket_requester_text]
        partner = self.env["res.partner"].create({"name": "Pat Ham", "email": "pat@example.com"})
        ticket = self.env["hams_helpdesk.ticket"].create(
            {"name": "Rotator stuck", "description": "<p>It stops at 90.</p>", "partner_id": partner.id, "user_id": self.env.ref("base.user_admin").id}
        )
        text = html2plaintext(self._notice(ticket).body)
        self.assertIn("It stops at 90.", text)
        self.assertIn("Subject: Rotator stuck", text)
        self.assertIn("Pat Ham", text)
        self.assertIn("pat@example.com", text)

    def test_04_handoff_and_shift_cc_carry_the_text(self):
        # Tests [@ANCHOR: hams_helpdesk:ticket_text_for_email]
        ticket = self.env["hams_helpdesk.ticket"].create({"name": "WHX Miami 2027", "description": "<p>The rotator is stuck.</p>"})
        block = html2plaintext(str(ticket._ticket_text_for_email()))
        self.assertIn("The rotator is stuck.", block)
        self.assertIn("Subject: WHX Miami 2027", block)
        self.assertNotIn("The rotator", html2plaintext(str(ticket._ticket_text_for_email(with_problem=False))))
