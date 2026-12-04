# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
"""Tests for pager_duty paths a coverage run showed no test reaches: the re-report gate for unit tickets, the heartbeat
RPC, the guard and the website scope of auto-resolve, and the admin fall-back of the 15 minute escalation."""
import datetime

from odoo import fields
from odoo.exceptions import AccessError
from odoo.tests.common import tagged
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase
from odoo.addons.pager_duty.models.incident import REPAGE_HOURS


@tagged("standard", "post_install", "-at_install")
class TestPagerCoverageGaps(HamsTransactionCase):
    def setUp(self):
        super().setUp()
        self.incident_model = self.env["pager.incident"]
        self.incident = self.incident_model.create({"source": "gap_src", "severity": "high", "description": "d"})
        self.safe_patch_object(type(self.env["bus.bus"]), "_sendone", create=True)

    # Tests [@ANCHOR: pager_duty:unit_report_due]
    def test_unit_report_due_without_a_ticket_is_true(self):
        self.incident.write({"helpdesk_ticket_id": 0, "helpdesk_ticket_model": False})
        self.assertTrue(self.incident._unit_report_due())

    # Tests [@ANCHOR: pager_duty:unit_report_due]
    def test_unit_report_due_for_a_foreign_ticket_model_is_true(self):
        self.incident.write({"helpdesk_ticket_id": 5, "helpdesk_ticket_model": "other.model"})
        self.assertTrue(self.incident._unit_report_due())

    # Tests [@ANCHOR: pager_duty:unit_report_due]
    def test_unit_report_due_for_a_vanished_ticket_is_true(self):
        self.incident.write({"helpdesk_ticket_id": 2_000_000_000, "helpdesk_ticket_model": "hams_helpdesk.ticket"})
        self.assertTrue(self.incident._unit_report_due())

    # Tests [@ANCHOR: pager_duty:unit_report_due]
    def test_unit_report_due_for_a_live_ticket_waits_for_the_repage_interval(self):
        self.incident.write({"helpdesk_ticket_id": 7, "helpdesk_ticket_model": "hams_helpdesk.ticket"})
        fake = type("FakeTicket", (), {"stage": "new"})()
        hit = type("Hit", (), {"exists": lambda self_: fake})()
        self.safe_patch_object(type(self.env["hams_helpdesk.ticket"]), "browse", lambda rec, ids=None: hit)
        now = fields.Datetime.now()
        # Never paged: due.
        self.incident.last_paged = False
        self.assertTrue(self.incident._unit_report_due())
        # Paged a moment ago: not due.
        self.incident.last_paged = now
        self.assertFalse(self.incident._unit_report_due())
        # Paged REPAGE_HOURS ago: due again.
        self.incident.last_paged = now - datetime.timedelta(hours=REPAGE_HOURS, seconds=5)
        self.assertTrue(self.incident._unit_report_due())
        # A closed ticket is due at once, however recent the page.
        self.incident.last_paged = now
        fake.stage = "closed"
        self.assertTrue(self.incident._unit_report_due())

    # Tests [@ANCHOR: pager_duty:check_heartbeat_rpc]
    def test_heartbeat_rpc_unknown_missing_stale_and_current(self):
        checks = self.env["pager.check"]
        self.assertFalse(checks.check_heartbeat_rpc("", 60))
        self.assertFalse(checks.check_heartbeat_rpc("no-such-uuid", 60))
        check = checks.create({"name": "hb gap", "check_type": "heartbeat", "heartbeat_uuid": "gap-hb-uuid"})
        self.assertFalse(checks.check_heartbeat_rpc("gap-hb-uuid", 60), "a check that never beat is not current")
        now = fields.Datetime.now()
        check.last_heartbeat = now - datetime.timedelta(seconds=30)
        self.assertTrue(checks.check_heartbeat_rpc("gap-hb-uuid", 60))
        check.last_heartbeat = now - datetime.timedelta(seconds=600)
        self.assertFalse(checks.check_heartbeat_rpc("gap-hb-uuid", 60))

    # Tests [@ANCHOR: auto_resolve_incidents]
    def test_auto_resolve_refuses_an_ordinary_member(self):
        member = self.env["res.users"].create({
            "name": "Gap Member", "login": "gap_member@example.com",
            "group_ids": [(6, 0, [self.env.ref("base.group_user").id])],
        })
        with self.assertRaises(AccessError):
            self.incident_model.with_user(member).auto_resolve_incidents("gap_src")
        self.incident.invalidate_recordset(["status"])
        self.assertEqual(self.incident.status, "open")

    # Tests [@ANCHOR: auto_resolve_incidents]
    def test_auto_resolve_with_a_website_leaves_other_websites_incidents(self):
        website = self.env["website"].create({"name": "Gap Own Site"})
        other = self.env["website"].create({"name": "Gap Other Site"})
        mine = self.incident_model.create(
            {"source": "gap_site", "severity": "high", "description": "d", "website_id": website.id})
        theirs = self.incident_model.create(
            {"source": "gap_site", "severity": "high", "description": "d", "website_id": other.id})
        self.env.user.group_ids = [(4, self.env.ref("pager_duty.group_pager_admin").id)]
        self.assertTrue(self.incident_model.auto_resolve_incidents("gap_site", website_id=website.id))
        mine.invalidate_recordset(["status"])
        theirs.invalidate_recordset(["status"])
        self.assertEqual(mine.status, "resolved")
        self.assertEqual(theirs.status, "open")

    # Tests [@ANCHOR: test_pager_escalation]
    def test_escalation_with_no_admin_posts_to_nobody_but_still_flags(self):
        self.env.cr.execute(
            "UPDATE pager_incident SET create_date = %s WHERE id = %s",
            (fields.Datetime.now() - datetime.timedelta(minutes=20), self.incident.id))
        self.incident.invalidate_recordset(["create_date"])
        group = self.env.ref("pager_duty.group_pager_admin")
        group.write({"user_ids": [(5, 0, 0)]})
        posted = self.safe_patch_object(type(self.incident), "message_post")
        self.incident_model.action_escalate_unacknowledged()
        self.incident.invalidate_recordset(["is_escalated"])
        self.assertTrue(self.incident.is_escalated)
        self.assertEqual(posted.call_args.kwargs["partner_ids"], [])
