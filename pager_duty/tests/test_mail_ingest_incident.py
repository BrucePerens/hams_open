# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
import base64
from datetime import timedelta

from odoo import fields
from odoo.tests.common import tagged
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase
from odoo.addons.hams_helpdesk.tests.bulk_mail_fixtures import (
    BULK_HEADERS,
    REAL_MISSED_SPAM_NAMES,
    SES_PASS_HEADERS,
    NotificationWatch,
    newsletter_body,
    raw_message,
)


@tagged("post_install", "-at_install", "standard")
class TestMailIngestIncident(HamsTransactionCase):
    """Mail to info@hams.com and postmaster@hams.com becomes a hams_helpdesk.ticket (spam filter included), never a pager
    incident: a pager incident, and its "[PAGER]" ticket, is only ever raised by our own monitors. 2026-11-26: marketing spam
    to info@ became "[PAGER] Executive Advisory Brief ..." ticket 188 through the old info@ -> pager.incident route.
    Verified end to end through the real ingest RPC entrypoint (hams_helpdesk.ticket.ingest_inbound_email()), the path
    production traffic uses."""

    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        cls.company = cls.env.ref("base.main_company")
        # Production configures hams.com's alias domain via the website settings UI, not a repo data file; a fresh test DB
        # has none, so message_process()'s alias-domain match would silently fail to resolve info@/postmaster@ without one.
        alias_domain = cls.env["mail.alias.domain"].search([("name", "=", "hams.com")], limit=1)
        if not alias_domain:
            alias_domain = cls.env["mail.alias.domain"].create({"name": "hams.com"})
        if cls.company.alias_domain_id != alias_domain:
            cls.company.alias_domain_id = alias_domain
        cls.ingest_user = cls.env.ref("hams_helpdesk.user_mail_ingest_service")

    def _ingest_raw(self, raw):
        self.env["hams_helpdesk.ticket"].with_user(self.ingest_user).ingest_inbound_email(base64.b64encode(raw).decode("ascii"))

    def _ticket(self, subject):
        return self.env["hams_helpdesk.ticket"].search([("name", "ilike", subject)], order="id desc", limit=1)

    def _on_duty_admin(self):
        user = self.env["res.users"].create(
            {
                "name": "Bulk Test On Duty",
                "login": "bulk_test_on_duty",
                "email": "bulk-test-on-duty@example.org",
                "group_ids": [(6, 0, [self.env.ref("pager_duty.group_pager_admin").id, self.env.ref("hams_helpdesk.group_helpdesk_manager").id])],
            }
        )
        now = fields.Datetime.now()
        self.env["calendar.event"].create(
            {"name": "Bulk test shift", "start": now - timedelta(hours=1), "stop": now + timedelta(hours=1), "is_pager_duty": True, "user_id": user.id}
        )
        return user

    def test_info_and_postmaster_aliases_point_at_tickets_not_incidents(self):
        # Tests [@ANCHOR: pager_duty_info_alias_claim]
        aliases = self.env["mail.alias"].search([("alias_name", "in", ("info", "postmaster"))])
        self.assertEqual(sorted(aliases.mapped("alias_name")), ["info", "postmaster"])
        self.assertEqual(set(aliases.mapped("alias_model_id.model")), {"hams_helpdesk.ticket"})

    def test_info_and_postmaster_mail_become_plain_tickets_and_no_incident(self):
        incidents_before = self.env["pager.incident"].search_count([])
        for to_addr, subject in (("info@hams.com", "General question about membership"), ("postmaster@hams.com", "Delivery problem report")):
            self._ingest_raw(raw_message(to_addr, subject, from_addr="visitor@example.com", html=False, headers=SES_PASS_HEADERS))
            ticket = self._ticket(subject)
            self.assertTrue(ticket, to_addr)
            self.assertEqual(ticket.name, subject, "a mail ticket carries no [PAGER] prefix")
            self.assertEqual(ticket.stage, "new")
        self.assertEqual(self.env["pager.incident"].search_count([]), incidents_before, "mail never becomes a pager incident")

    def test_info_email_with_on_duty_admin_posts_assignment_note_as_request_user(self):
        # Tests [@ANCHOR: hams_helpdesk:COMM_automated_routing_and_notification]
        """The production path of the 2026-09-27 incident (12 AccessErrors on every info@hams.com mail): the ingest daemon's RPC
        call -> info@ -> helpdesk ticket create() -> _automated_routing_and_notification() -> message_post(partner_ids=[on-duty
        admin's partner]) -> Many2many.write_real() re-checking res.partner read as the RPC caller. The transaction's default env
        is the ingest account exactly as odoo/service/model.py sets it for every RPC call; nothing is mocked."""
        on_duty = self._on_duty_admin()
        ingest_env = self.env(user=self.ingest_user.id)
        transaction = self.env.transaction
        previous_default_env = transaction.default_env
        transaction.default_env = ingest_env
        self.addCleanup(setattr, transaction, "default_env", previous_default_env)
        ingest_env["hams_helpdesk.ticket"].ingest_inbound_email(
            base64.b64encode(raw_message("info@hams.com", "Needs an on-duty reply", from_addr="visitor@example.com", html=False, headers=SES_PASS_HEADERS)).decode("ascii")
        )
        ticket = self._ticket("Needs an on-duty reply")
        self.assertTrue(ticket)
        self.assertEqual(ticket.user_id, on_duty)
        self.assertTrue(
            ticket.message_ids.filtered(lambda message: on_duty.partner_id in message.partner_ids),
            "The on-duty assignment note must have been posted.",
        )

    def test_info_bulk_newsletter_is_quarantined_and_mails_nobody(self):
        # Tests [@ANCHOR: hams_helpdesk:inbound_spam_reasons]
        # The mail has no subject pattern: only its headers and HTML shape say what it is.
        self._on_duty_admin()
        watch = NotificationWatch(self)
        subject = REAL_MISSED_SPAM_NAMES[1]
        self._ingest_raw(raw_message("info@hams.com", subject, headers=SES_PASS_HEADERS + BULK_HEADERS))
        ticket = self._ticket(subject)
        self.assertEqual(ticket.stage, "spam", "in the visible quarantine, not deleted")
        self.assertFalse(self.env["pager.incident"].search([("name", "ilike", subject)]))
        self.assertEqual(watch.mails().ids, [], "no email")
        self.assertEqual(watch.notifications().ids, [], "no notification row")

    def test_info_mail_from_a_member_is_not_flagged_and_a_ses_fail_still_is(self):
        member = self.env["res.users"].create({"name": "Member Sender", "login": "member_sender", "email": "member-sender@example.org"})
        subject = REAL_MISSED_SPAM_NAMES[4]
        self._ingest_raw(raw_message("info@hams.com", subject, from_addr="member-sender@example.org", headers=BULK_HEADERS))
        self.assertEqual(self._ticket(subject).stage, "new")
        self.assertTrue(member.partner_id)
        self._ingest_raw(
            raw_message("info@hams.com", "Plain question", from_addr="visitor@example.com", html=False, headers="X-SES-Spam-Verdict: FAIL\r\nX-SES-Virus-Verdict: PASS\r\n")
        )
        self.assertEqual(self._ticket("Plain question").stage, "spam")

    def test_info_mail_from_a_spoofed_member_is_judged_as_a_stranger(self):
        # The same bulk mail that a real member's address exempts (test above) is not exempt when SES says the From is forged.
        self.env["res.users"].create({"name": "Spoofed Member", "login": "spoofed_member", "email": "spoofed-member@example.org"})
        subject = REAL_MISSED_SPAM_NAMES[4]
        forged = "Authentication-Results: amazonses.com; spf=fail smtp.mailfrom=evil.example.net; dkim=none; dmarc=none\r\n"
        self._ingest_raw(raw_message("info@hams.com", subject, from_addr="spoofed-member@example.org", headers=BULK_HEADERS + forged))
        self.assertEqual(self._ticket(subject).stage, "spam")

    def test_monitoring_incidents_are_never_run_through_the_mail_filter(self):
        # Tests [@ANCHOR: pd_helpdesk_adapter]
        # "DX Spot Feed Freshness" and the other monitoring names must stay in "new" whatever their description looks like:
        # the filter applies to inbound mail sources only.
        for name in ("DX Spot Feed Freshness", "Backup Manager: hams_prod_pgbackrest_b2", "INC-AUTO"):
            incident = self.env["pager.incident"].create(
                {"name": name, "source": name, "severity": "high", "description": newsletter_body()}
            )
            incident.action_generate_helpdesk_ticket()
            ticket = self.env["hams_helpdesk.ticket"].browse(incident.helpdesk_ticket_id)
            self.assertEqual(ticket.stage, "new", name)
            self.assertEqual(incident.status, "open", name)
