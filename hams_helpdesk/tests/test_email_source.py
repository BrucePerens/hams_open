# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""The raw email is kept with the ticket it opened and shown to staff, and only staff, as inert plain text."""
import base64

from odoo.tests.common import new_test_user, tagged
from odoo.addons.zero_sudo.tests.common import HamsHttpCase

MODULE = "odoo.addons.hams_helpdesk.models.helpdesk_ticket"
RAW = (
    b"From: Phisher <bad@example.com>\r\n"
    b"To: support@hams.com\r\n"
    b"Subject: Verify your account\r\n"
    b"Message-ID: <source-test-1@example.com>\r\n"
    b"X-Odd-Header: kept\r\n"
    b"Content-Type: text/html; charset=utf-8\r\n"
    b"\r\n"
    b"<a href=\"http://evil.example/x\">click</a><script>alert(1)</script>\xff\r\n"
)


@tagged("post_install", "-at_install", "standard")
class TestEmailSource(HamsHttpCase):
    def setUp(self):
        super().setUp()
        company = self.env.ref("base.main_company")
        domain = self.env["mail.alias.domain"].search([("name", "=", "hams.com")], limit=1)
        company.alias_domain_id = domain or self.env["mail.alias.domain"].create({"name": "hams.com"})
        self.safe_patch(MODULE + ".get_redis_connection", return_value=object())
        self.safe_patch(MODULE + ".expiring_counter", return_value=1)
        self.Ticket = self.env["hams_helpdesk.ticket"]
        new_test_user(self.env, "source_staff", groups="hams_helpdesk.group_helpdesk_user", password="source_staff")
        new_test_user(self.env, "source_member", groups="base.group_portal", password="source_member")

    def _ingest(self, raw):
        ingest = self.env.ref("hams_helpdesk.user_mail_ingest_service")
        self.Ticket.with_user(ingest).ingest_inbound_email(base64.b64encode(raw).decode("ascii"))
        return self.Ticket.search([], order="id desc", limit=1)

    def test_01_the_ingested_bytes_are_kept_and_shown_to_staff_as_plain_text(self):
        # Tests [@ANCHOR: hams_helpdesk:email_source_route]
        # Tests [@ANCHOR: hams_helpdesk:raw_email_capped]
        # Tests [@ANCHOR: hams_helpdesk:action_view_source]
        # Tests [@ANCHOR: hams_helpdesk:view_source_button]
        ticket = self._ingest(RAW)
        self.assertEqual(base64.b64decode(ticket.raw_email), RAW)
        self.assertTrue(ticket.has_raw_email)
        self.authenticate("source_staff", "source_staff")
        response = self.url_open(ticket.action_view_source()["url"])
        self.assertEqual(response.status_code, 200)
        self.assertEqual(response.headers["Content-Type"], "text/plain; charset=utf-8")
        self.assertEqual(response.headers["X-Content-Type-Options"], "nosniff")
        self.assertIn("sandbox", response.headers["Content-Security-Policy"])
        self.assertIn("X-Odd-Header: kept", response.text)
        self.assertIn('<a href="http://evil.example/x">', response.text)

    def test_02_a_member_is_refused(self):
        # Tests [@ANCHOR: hams_helpdesk:email_source_route]
        ticket = self._ingest(RAW)
        self.authenticate("source_member", "source_member")
        self.assertEqual(self.url_open("/helpdesk/ticket/%d/source" % ticket.id).status_code, 404)

    def test_03_a_large_mail_is_cut(self):
        # Tests [@ANCHOR: hams_helpdesk:raw_email_capped]
        self.safe_patch(MODULE + "._RAW_EMAIL_MAX_BYTES", new=len(RAW) - 10)
        kept = base64.b64decode(self._ingest(RAW).raw_email)
        self.assertTrue(kept.startswith(RAW[:-10]))
        self.assertIn(b"10 more bytes were not kept", kept)

    def test_04_an_older_ticket_gets_its_mail_back_by_message_id(self):
        # Tests [@ANCHOR: hams_helpdesk:attach_raw_email]
        ticket = self._ingest(RAW)
        ticket.write({"raw_email": False, "has_raw_email": False})
        self.assertFalse(self.Ticket._attach_raw_email(RAW.replace(b"source-test-1@", b"someone-else@")))
        self.assertEqual(self.Ticket._attach_raw_email(RAW), ticket.id)
        self.assertEqual(base64.b64decode(ticket.raw_email), RAW)
        self.assertFalse(self.Ticket._attach_raw_email(RAW), "a ticket that has its source is left alone")
