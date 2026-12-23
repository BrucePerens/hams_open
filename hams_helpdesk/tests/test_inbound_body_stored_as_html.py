# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
# -*- coding: utf-8 -*-
"""An inbound HTML email is stored as HTML on the ticket, never as escaped text, so the chatter renders it (owner report: raw markup)."""
import base64
from odoo.tests.common import tagged
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase

HTML = ('<table><tr><td><table><tr><td>Dear <strong>Exhibitors</strong>, <a href="http://x.example/a">Book</a>'
        '</td></tr></table></td></tr></table>')

@tagged("post_install", "-at_install", "standard")
class TestInboundBodyStoredAsHtml(HamsTransactionCase):
    def test_inbound_html_email_body_is_stored_as_markup(self):
        company = self.env.ref("base.main_company")
        ad = self.env["mail.alias.domain"].search([("name", "=", "hams.com")], limit=1) or self.env["mail.alias.domain"].create({"name": "hams.com"})
        company.alias_domain_id = ad
        self.safe_patch("odoo.addons.hams_helpdesk.models.helpdesk_ticket.get_redis_connection", return_value=object())
        self.safe_patch("odoo.addons.hams_helpdesk.models.helpdesk_ticket.expiring_counter", side_effect=lambda c, k, w, amount=1: 1)
        raw = ("From: customer@example.com\r\nTo: support@hams.com\r\nSubject: Probe html\r\nMessage-ID: <probe1@example.com>\r\n"
               "Content-Type: text/html; charset=utf-8\r\n\r\n" + HTML + "\r\n").encode()
        user = self.env.ref("hams_helpdesk.user_mail_ingest_service")
        self.env["hams_helpdesk.ticket"].with_user(user).ingest_inbound_email(base64.b64encode(raw).decode())
        t = self.env["hams_helpdesk.ticket"].search([("name", "ilike", "Probe html")], limit=1)
        messages = t.message_ids.filtered(lambda m: m.message_type == "email")
        self.assertEqual(len(messages), 1)
        body = str(messages.body)
        self.assertIn("<table>", body)
        self.assertIn("<strong>Exhibitors</strong>", body)
        self.assertNotIn("&lt;", body, "the email body must not be stored as escaped text")
