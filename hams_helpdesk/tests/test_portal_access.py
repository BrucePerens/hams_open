# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
"""Who may see, close and open tickets on the /my/ticket pages: a member reaches only their own tickets, and a
forged POST body cannot make a ticket of a type the portal withholds."""
import re

from odoo.addons.hams_helpdesk.controllers import portal as portal_controller
from odoo.exceptions import AccessError
from odoo.addons.zero_sudo.tests.common import HamsHttpCase
from odoo.tests.common import tagged


@tagged("post_install", "-at_install")
class TestPortalTicketAccess(HamsHttpCase):
    def setUp(self):
        super().setUp()
        portal = self.env.ref("base.group_portal")
        self.member = self.env["res.users"].create(
            {"name": "Access Member", "login": "helpdesk_access_member", "password": "helpdesk_access_member",
             "group_ids": [(6, 0, [portal.id])]}
        )
        self.other = self.env["res.users"].create(
            {"name": "Access Other", "login": "helpdesk_access_other", "password": "helpdesk_access_other",
             "group_ids": [(6, 0, [portal.id])]}
        )
        Ticket = self.env["hams_helpdesk.ticket"]
        self.mine = Ticket.create({"name": "Access Mine", "description": "<p>x</p>", "partner_id": self.member.partner_id.id})
        self.theirs = Ticket.create(
            {"name": "Access Secret Subject", "description": "<p>x</p>", "partner_id": self.other.partner_id.id}
        )
        self.authenticate("helpdesk_access_member", "helpdesk_access_member")

    def _csrf(self):
        page = self.url_open("/my/ticket/%s" % self.mine.id).text
        match = re.search(r'name="csrf_token"\s+value="([^"]+)"', page)
        self.assertTrue(match, "the ticket page carries a CSRF token")
        return match.group(1)

    def _post(self, path, **data):
        data["csrf_token"] = self._csrf()
        return self.url_open(path, data=data, allow_redirects=False)

    # Tests [@ANCHOR: hams_helpdesk:COMM_portal_ticket_detail]
    def test_a_member_cannot_open_another_members_ticket(self):
        response = self.url_open("/my/ticket/%s" % self.theirs.id, allow_redirects=False)
        self.assertEqual(response.status_code, 303)
        self.assertTrue(response.headers["Location"].endswith("/my"), response.headers["Location"])
        self.assertNotIn("Access Secret Subject", response.text)

    # Tests [@ANCHOR: hams_helpdesk:COMM_portal_ticket_close]
    def test_a_member_cannot_close_another_members_ticket(self):
        response = self._post("/my/ticket/%s/close" % self.theirs.id)
        self.assertEqual(response.status_code, 303)
        self.assertTrue(response.headers["Location"].endswith("/my"), response.headers["Location"])
        self.theirs.invalidate_recordset()
        self.assertNotEqual(self.theirs.stage, "closed")

    # Tests [@ANCHOR: hams_helpdesk:COMM_portal_ticket_close]
    def test_a_member_can_close_their_own_ticket(self):
        response = self._post("/my/ticket/%s/close" % self.mine.id)
        self.assertEqual(response.status_code, 303)
        self.assertTrue(response.headers["Location"].endswith("/my/ticket/%s" % self.mine.id))
        self.mine.invalidate_recordset()
        self.assertEqual(self.mine.stage, "closed")

    # [@ANCHOR: hams_helpdesk:test_a_blank_subject_keeps_what_was_typed]
    # Tests [@ANCHOR: hams_helpdesk:COMM_portal_ticket_new]
    # Tests [@ANCHOR: hams_helpdesk:portal_submit_blank_subject]
    def test_a_submission_without_a_subject_creates_nothing_and_keeps_what_was_typed(self):
        before = self.env["hams_helpdesk.ticket"].search_count([])
        for blank in ("", "   "):
            response = self._post("/my/tickets/submit", name=blank, description="no subject but long text")
            self.assertEqual(response.status_code, 200)
            self.assertIn("Give the ticket a subject.", response.text)
            self.assertIn("no subject but long text", response.text)
        self.assertEqual(self.env["hams_helpdesk.ticket"].search_count([]), before)

    # Tests [@ANCHOR: hams_helpdesk:portal_submit_rate_limited]
    # [@ANCHOR: hams_helpdesk:test_a_member_over_the_hourly_ticket_limit_creates_nothing_and_is_told_to_wait]
    def test_a_member_over_the_hourly_ticket_limit_creates_nothing_and_is_told_to_wait(self):
        # Limit 0 makes the very first submission count as over the limit whatever the counter held before.
        self.safe_patch_object(portal_controller, "TICKETS_PER_HOUR", 0)
        before = self.env["hams_helpdesk.ticket"].search_count([])
        response = self._post("/my/tickets/submit", name="Flood ticket", description="d")
        self.assertEqual(response.status_code, 429)
        self.assertIn("too quickly", response.text)
        self.assertEqual(self.env["hams_helpdesk.ticket"].search_count([]), before)

    # Tests [@ANCHOR: hams_helpdesk:COMM_portal_ticket_new]
    def test_a_forged_ticket_type_falls_back_to_general(self):
        forged_types = ("server_exception", "csam_enticement_trafficking", "no_such_type")
        for forged in forged_types:
            self._post("/my/tickets/submit", name="Forged type %s" % forged, description="d", ticket_type=forged)
        tickets = self.env["hams_helpdesk.ticket"].search([("name", "in", ["Forged type %s" % f for f in forged_types])])
        self.assertEqual(len(tickets), 3)
        self.assertEqual(set(tickets.mapped("ticket_type")), {"general"})

    # Tests [@ANCHOR: hams_helpdesk:COMM_portal_ticket_detail]
    # Tests [@ANCHOR: hams_helpdesk:COMM_portal_ticket_close]
    # Tests [@ANCHOR: hams_helpdesk:portal_my_tickets]
    def test_the_reported_member_cannot_see_or_close_a_mandatory_report_ticket(self):
        # The partner of a mandatory-report ticket is the REPORTED member: seeing, closing or being mailed about it tips them off.
        report = self.env["hams_helpdesk.ticket"].create(
            {"name": "Mandatory Report Subject", "description": "<p>x</p>", "partner_id": self.member.partner_id.id,
             "ticket_type": "csam_enticement_trafficking"}
        )
        listing = self.url_open("/my/tickets").text
        self.assertIn("Access Mine", listing)
        self.assertNotIn("Mandatory Report Subject", listing)
        detail = self.url_open("/my/ticket/%s" % report.id, allow_redirects=False)
        self.assertEqual(detail.status_code, 303)
        self.assertNotIn("Mandatory Report Subject", detail.text)
        self._post("/my/ticket/%s/close" % report.id)
        report.invalidate_recordset()
        self.assertNotEqual(report.stage, "closed")
        self.assertFalse(report.with_user(self.member).search_count([("id", "=", report.id)]), "the portal rule hides it")

    # Tests [@ANCHOR: hams_helpdesk:COMM_portal_ticket_detail]
    # Tests [@ANCHOR: hams_helpdesk:COMM_portal_ticket_close]
    # Tests [@ANCHOR: hams_helpdesk:portal_my_tickets]
    def test_a_quarantined_spam_ticket_is_not_shown_to_the_member_it_names(self):
        # Mail with a forged From line becomes a ticket of the member it names, in the spam stage: the sender's text must not
        # appear on that member's own pages.
        spam = self.env["hams_helpdesk.ticket"].create(
            {"name": "Forged Phish Subject", "description": "<p>x</p>", "partner_id": self.member.partner_id.id, "stage": "spam"}
        )
        self.assertNotIn("Forged Phish Subject", self.url_open("/my/tickets").text)
        detail = self.url_open("/my/ticket/%s" % spam.id, allow_redirects=False)
        self.assertEqual(detail.status_code, 303)
        self.assertNotIn("Forged Phish Subject", detail.text)
        self._post("/my/ticket/%s/close" % spam.id)
        spam.invalidate_recordset()
        self.assertEqual(spam.stage, "spam")
        self.assertFalse(spam.with_user(self.member).search_count([("id", "=", spam.id)]), "the portal rule hides it")

    # Tests [@ANCHOR: hams_helpdesk:COMM_prepare_home_portal_values]
    def test_the_portal_home_ticket_count_is_only_the_members_own_visible_tickets(self):
        Ticket = self.env["hams_helpdesk.ticket"]
        Ticket.create({"name": "Count Report", "description": "<p>x</p>", "partner_id": self.member.partner_id.id,
                       "ticket_type": "csam_enticement_trafficking"})
        Ticket.create({"name": "Count Spam", "description": "<p>x</p>", "partner_id": self.member.partner_id.id, "stage": "spam"})
        result = self.make_jsonrpc_request("/my/counters", {"counters": ["ticket_count"]})
        self.assertEqual(result["ticket_count"], 1, "only 'Access Mine': not the other member's, the report or the spam ticket")

    # Tests [@ANCHOR: hams_helpdesk:COMM_portal_ticket_detail]
    # Tests [@ANCHOR: hams_helpdesk:COMM_portal_ticket_close]
    def test_a_ticket_that_does_not_exist_or_belongs_to_another_website_redirects_home(self):
        other_site = self.env["website"].create({"name": "Other Ticket Site"})
        elsewhere = self.env["hams_helpdesk.ticket"].create(
            {"name": "Elsewhere Subject", "description": "<p>x</p>", "partner_id": self.member.partner_id.id,
             "website_id": other_site.id})
        missing_id = elsewhere.id + 100000
        for ticket_id in (elsewhere.id, missing_id):
            detail = self.url_open("/my/ticket/%s" % ticket_id, allow_redirects=False)
            self.assertEqual(detail.status_code, 303, ticket_id)
            self.assertTrue(detail.headers["Location"].endswith("/my"), detail.headers["Location"])
            self.assertNotIn("Elsewhere Subject", detail.text)
        closed = self._post("/my/ticket/%s/close" % missing_id)
        self.assertTrue(closed.headers["Location"].endswith("/my"), closed.headers["Location"])

    # Tests [@ANCHOR: hams_helpdesk:portal_my_tickets]
    def test_tickets_created_together_page_without_repeats_or_gaps(self):
        # Tickets made in one transaction share a create_date: the page order must still be total (newest id first).
        Ticket = self.env["hams_helpdesk.ticket"]
        made = Ticket.create(
            [{"name": "Tie Order %02d" % n, "description": "<p>x</p>", "partner_id": self.member.partner_id.id}
             for n in range(45)]
        )
        self.env.cr.execute("UPDATE hams_helpdesk_ticket SET create_date = %s WHERE id IN %s", ("2026-01-01 00:00:00", tuple(made.ids)))
        seen = []
        for path in ("/my/tickets", "/my/tickets/page/2", "/my/tickets/page/3"):
            seen += re.findall(r"Tie Order (\d\d)", self.url_open(path).text)
        expected = ["%02d" % n for n in sorted(range(45), reverse=True)]
        self.assertEqual(seen, expected, "every ticket exactly once, in id order within the shared create_date")

    # [@ANCHOR: hams_helpdesk:test_a_member_cannot_subscribe_other_partners_to_their_ticket]
    # Tests [@ANCHOR: hams_helpdesk:portal_no_subscribing_others]
    def test_a_member_cannot_subscribe_other_partners_to_their_ticket(self):
        mine = self.mine.with_user(self.member)
        stranger = self.other.partner_id
        with self.assertRaises(AccessError):
            mine.message_subscribe(partner_ids=[stranger.id])
        with self.assertRaises(AccessError):
            mine.write({"message_follower_ids": [(0, 0, {"partner_id": stranger.id, "res_model": mine._name, "res_id": mine.id})]})
        self.assertNotIn(stranger, self.mine.message_partner_ids)
        # a member may still follow their own ticket
        mine.message_subscribe(partner_ids=[self.member.partner_id.id])
        self.assertIn(self.member.partner_id, self.mine.message_partner_ids)
    # [@ANCHOR: hams_helpdesk:test_a_member_cannot_read_the_staff_only_ticket_fields]
    # Tests [@ANCHOR: hams_helpdesk:portal_staff_fields_unreadable]
    def test_a_member_cannot_read_the_staff_only_ticket_fields(self):
        mine = self.mine.with_user(self.member)
        self.assertEqual(mine.read(["name", "stage"])[0]["name"], "Access Mine")
        for field in ("triage_reasons", "suspicion_score", "notify_state", "ncmec_report_state"):
            with self.assertRaises(AccessError, msg=field):
                mine.read([field])
