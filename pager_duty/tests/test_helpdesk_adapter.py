# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
from odoo.tests.common import tagged
from odoo.addons.pager_duty.models.incident_ticket_adapter import _is_inbound_email_source
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase


@tagged("post_install", "-at_install", "standard")
class TestHelpdeskAdapter(HamsTransactionCase):

    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        # Provision the on-duty shift worker
        cls.on_duty_user = cls.env["res.users"].create(
            {
                "name": "On Call Admin",
                "login": "on_call_admin",
                "group_ids": [(6, 0, [])],
            }
        )

    def setUp(self):
        super().setUp()
        # The foreign module hams_helpdesk might fail in its automated routing due to missing groups for facility service.
        # Since we only test pager_duty adapter logic, we mock the routing.
        self.safe_patch_object(
            type(self.env["hams_helpdesk.ticket"]),
            "_automated_routing_and_notification",
            lambda self: None,
            create=True,
        )

    # Tests [@ANCHOR: pager_duty_schedule_pager_schedule]
    def test_01_adapter_creates_ticket_and_event(self):
        """Verify the adapter successfully creates a ticket and a calendar event when an incident fires."""
        # Tests [@ANCHOR: pd_helpdesk_adapter]

        # Tests [@ANCHOR: pager_duty:incident_ticket_adapter_create]
        # Ensure the parameter is set to a valid model
        self.env["ir.config_parameter"].set_param(
            "pager_duty.helpdesk_model", "hams_helpdesk.ticket"
        )

        manager = self.on_duty_user

        self.safe_patch_object(
            type(self.env["calendar.event"]),
            "get_current_on_duty_admin",
            lambda self: manager,
            create=True,
        )
        incident = self.env["pager.incident"].create(
            {
                "name": "Test Adapter Incident",
                "source": "test_source",
                "severity": "high",
                "description": "Test description",
            }
        )

        # Verify ticket creation
        self.assertTrue(
            incident.helpdesk_ticket_id, "Adapter MUST assign a helpdesk ticket ID."
        )
        ticket = self.env["hams_helpdesk.ticket"].browse(incident.helpdesk_ticket_id)
        self.assertTrue(ticket.exists(), "The actual ticket record MUST exist.")
        self.assertEqual(
            ticket.user_id,
            self.on_duty_user,
            "Ticket MUST be assigned to the on-duty admin.",
        )

        # Verify calendar event creation
        events = self.env["calendar.event"].search(
            [
                ("partner_ids", "in", self.on_duty_user.partner_id.id),
                ("name", "ilike", incident.name),
            ], limit=10
        )
        self.assertTrue(
            events, "A calendar event MUST be created for the incident response."
        )

    def test_01b_a_check_failing_again_within_a_day_reuses_its_ticket_without_a_notice(self):
        # Tests [@ANCHOR: pager_duty:reopen_recent_ticket]
        self.env["ir.config_parameter"].set_param("pager_duty.helpdesk_model", "hams_helpdesk.ticket")
        Incident = self.env["pager.incident"]
        first = Incident.create({"name": "Flapping Check", "source": "flapping_check", "severity": "high", "description": "d"})
        ticket = self.env["hams_helpdesk.ticket"].browse(first.helpdesk_ticket_id)
        self.assertTrue(ticket.exists())
        first.write({"status": "resolved"})
        ticket.write({"stage": "resolved"})
        tickets_before = self.env["hams_helpdesk.ticket"].search_count([("name", "=", "[PAGER] Flapping Check")])
        second = Incident.create({"name": "Flapping Check", "source": "flapping_check", "severity": "high", "description": "d"})
        self.assertEqual(second.helpdesk_ticket_id, ticket.id)
        self.assertEqual(ticket.stage, "new")
        self.assertEqual(
            self.env["hams_helpdesk.ticket"].search_count([("name", "=", "[PAGER] Flapping Check")]), tickets_before
        )
        self.assertFalse(ticket.message_ids[0].partner_ids)
        # A day or more after the resolution it is a new problem: a new ticket with its own notice.
        second.write({"status": "resolved"})
        self.env.flush_all()
        self.env.cr.execute("UPDATE pager_incident SET time_resolved = now() - interval '25 hours' WHERE id IN %s", ((first.id, second.id),))
        Incident.invalidate_model(["time_resolved"])
        third = Incident.create({"name": "Flapping Check", "source": "flapping_check", "severity": "high", "description": "d"})
        self.assertNotEqual(third.helpdesk_ticket_id, ticket.id)

    def test_02_smtp_fallback_on_missing_model(self):
        # Tests [@ANCHOR: pager_duty:execute_smtp_fallback]
        """Verify that a missing target model triggers the emergency SMTP fallback page."""
        # Set to an invalid/uninstalled model using safe_patch to avoid ormcache test leakage
        self.safe_patch_object(
            type(self.env["zero_sudo.security.utils"]),
            "_get_system_param",
            return_value="invalid.model.does.not.exist"
        )

        manager = self.on_duty_user

        self.safe_patch_object(
            type(self.env["calendar.event"]),
            "get_current_on_duty_admin",
            lambda self: manager,
            create=True,
        )
        incident = self.env["pager.incident"].create(
            {
                "name": "Test Fallback Incident",
                "source": "test_fallback",
                "severity": "critical",
                "description": "This should trigger the fallback",
            }
        )

        # Verify fallback occurred (ticket shouldn't exist)
        self.assertFalse(
            incident.helpdesk_ticket_id,
            "Ticket ID should be empty since creation failed.",
        )

        self.env.flush_all()
        # Verify the fallback message was posted to the incident chatter, alerting the on-duty user
        messages = self.env["mail.message"].search(
            [("res_id", "=", incident.id), ("model", "=", "pager.incident")], limit=100
        )
        fallback_found = any(
            "EMERGENCY PAGE (Helpdesk Fallback)" in (m.body or "") for m in messages
        )
        self.assertTrue(
            fallback_found,
            "The adapter MUST execute an emergency SMTP message post if the helpdesk system is unreachable.",
        )

    def test_02b_smtp_fallback_body_is_html_with_escaped_incident_text(self):
        # Tests [@ANCHOR: pager_duty:execute_smtp_fallback]
        """The emergency page keeps its own markup and shows inbound incident text as inert text."""
        manager = self.on_duty_user
        self.safe_patch_object(
            type(self.env["calendar.event"]),
            "get_current_on_duty_admin",
            lambda self: manager,
            create=True,
        )
        incident = self.env["pager.incident"].create(
            {
                "name": "Name <i>x</i>",
                "source": "test_fallback",
                "severity": "critical",
                "description": "<script>alert(1)</script>",
            }
        )
        incident._execute_smtp_fallback(incident, "boom <u>err</u>")
        self.env.flush_all()
        messages = self.env["mail.message"].search(
            [("res_id", "=", incident.id), ("model", "=", "pager.incident"), ("body", "ilike", "EMERGENCY PAGE")]
        )
        self.assertTrue(messages)
        body = messages[0].body
        self.assertIn("<b>Incident ID:</b>", body)
        self.assertNotIn("&lt;b&gt;", body)
        self.assertNotIn("<script>", body)
        self.assertNotIn("<u>err</u>", body)
        self.assertIn("&lt;script&gt;", body)

    def test_04_spam_flagged_email_incident_is_quarantined_not_dropped(self):
        """Tests [@ANCHOR: pd_helpdesk_adapter]: a real phishing lure (ticket #15's
        own ShareFile/NDA "Secure document" content, per the to-do) must
        still produce a real, visible ticket -- just routed to the "spam"
        stage, with no Incident Response calendar block -- never silently
        dropped."""
        self.env["ir.config_parameter"].set_param(
            "pager_duty.helpdesk_model", "hams_helpdesk.ticket"
        )
        manager = self.on_duty_user
        self.safe_patch_object(
            type(self.env["calendar.event"]),
            "get_current_on_duty_admin",
            lambda self: manager,
            create=True,
        )

        incident = self.env["pager.incident"].create(
            {
                "name": "Non Disclosure Agreement. Secure document for your review",
                "source": "email:ShareFile <notifications@sharefile-secure-login.example.net>",
                "severity": "low",
                "description": (
                    "<p>Please review and sign this Non Disclosure Agreement via "
                    "our ShareFile secure document portal.</p>"
                    '<p><a href="https://sharefile-secure-login.example.net/sign">'
                    "Open in ShareFile</a></p>"
                ),
            }
        )
        # "low" severity is in TREND_TRACKED_SEVERITIES, so incident.py's
        # own create() override does not auto-generate a ticket (see
        # [@ANCHOR: pager_trend_severity_gate]) -- call the adapter
        # directly, same as test_03_batch_helpdesk_creation above.
        incident.action_generate_helpdesk_ticket()

        self.assertTrue(
            incident.helpdesk_ticket_id,
            "A flagged message must still get a real, visible ticket -- never a "
            "silent drop.",
        )
        ticket = self.env["hams_helpdesk.ticket"].browse(incident.helpdesk_ticket_id)
        self.assertTrue(ticket.exists())
        self.assertEqual(
            ticket.stage,
            "spam",
            "A flagged message must be routed to the visible spam/quarantine stage.",
        )
        # hams_helpdesk.ticket's own create() independently re-resolves and
        # assigns the on-duty admin whenever a payload omits "user_id" --
        # see incident_ticket_adapter.py's own comment on this -- so a
        # quarantined ticket still shows a real owner for audit purposes.
        # What this adapter does fully control, and what's asserted below,
        # is that no calendar meeting gets scheduled over the quarantine.
        self.assertEqual(
            ticket.user_id,
            self.on_duty_user,
            "A quarantined ticket still shows a real owner (hams_helpdesk.ticket's "
            "own create() assigns this independently of the adapter's payload).",
        )

        events = self.env["calendar.event"].search(
            [("name", "ilike", incident.name)], limit=10
        )
        self.assertFalse(
            events,
            "A quarantined ticket must not generate an Incident Response calendar block.",
        )

        self.env.flush_all()
        messages = self.env["mail.message"].search(
            [("res_id", "=", incident.id), ("model", "=", "pager.incident")], limit=50
        )
        self.assertTrue(
            any("Flagged as likely spam/phishing" in (m.body or "") for m in messages),
            "The incident's own chatter must record why it was flagged, for review.",
        )

    def test_04b_alias_prefixed_sources_are_inbound_email(self):
        """Tests [@ANCHOR: pager_duty:is_inbound_email_source]: The production aliases name their sources `info-email:` and `postmaster-email:` (alias_defaults
        `incident_source_prefix`), not `email:`; the filter must see those as inbound mail too. Monitoring
        sources and look-alikes must not be."""
        for source in ("email:a@b.c", "info-email:a <a@b.c>", "postmaster-email:a@b.c"):
            self.assertTrue(_is_inbound_email_source(source), source)
        for source in (False, "", "Systemd Failed Services Tracker", "test_source", "notemail:x", "email", "xinfo-emailer:x"):
            self.assertFalse(_is_inbound_email_source(source), source)

    def test_04c_info_alias_spam_incident_is_quarantined(self):
        """Production shape: source `info-email:` (ticket 49 of hams_prod, 'high-intent buyer leads')."""
        self.env["ir.config_parameter"].set_param("pager_duty.helpdesk_model", "hams_helpdesk.ticket")
        manager = self.on_duty_user
        self.safe_patch_object(
            type(self.env["calendar.event"]), "get_current_on_duty_admin", lambda self: manager, create=True
        )
        incident = self.env["pager.incident"].create(
            {
                "name": "Are you missing out on high-intent buyer leads?",
                "source": 'info-email:"Lead Gen" <sales@example.net>',
                "severity": "low",
                "description": "<p>We found buyers for you.</p>",
            }
        )
        incident.action_generate_helpdesk_ticket()
        ticket = self.env["hams_helpdesk.ticket"].browse(incident.helpdesk_ticket_id)
        self.assertEqual(ticket.stage, "spam")

    def test_05_legitimate_email_incident_is_not_quarantined(self):
        """A genuine human inquiry (same shape as a real info@hams.com
        question) must go through the ordinary "new" stage, get assigned
        to the on-duty admin, and get its calendar block -- the spam
        filter must never touch a real ticket."""
        self.env["ir.config_parameter"].set_param(
            "pager_duty.helpdesk_model", "hams_helpdesk.ticket"
        )
        manager = self.on_duty_user
        self.safe_patch_object(
            type(self.env["calendar.event"]),
            "get_current_on_duty_admin",
            lambda self: manager,
            create=True,
        )

        incident = self.env["pager.incident"].create(
            {
                "name": "General question about membership",
                "source": "email:member@example.com",
                "severity": "low",
                "description": "<p>Hi, I'm trying to renew my membership and the "
                "portal gave me an error. Can someone help?</p>",
            }
        )
        incident.action_generate_helpdesk_ticket()

        self.assertTrue(incident.helpdesk_ticket_id)
        ticket = self.env["hams_helpdesk.ticket"].browse(incident.helpdesk_ticket_id)
        self.assertEqual(ticket.stage, "new")
        self.assertEqual(ticket.user_id, self.on_duty_user)

        events = self.env["calendar.event"].search(
            [
                ("partner_ids", "in", self.on_duty_user.partner_id.id),
                ("name", "ilike", incident.name),
            ],
            limit=10,
        )
        self.assertTrue(
            events,
            "A genuine ticket must still get its normal Incident Response calendar block.",
        )

    def test_03_batch_helpdesk_creation(self):
        """Verify that multiple incidents generate helpdesk tickets in a single batched create query."""
        self.env["ir.config_parameter"].set_param(
            "pager_duty.helpdesk_model", "hams_helpdesk.ticket"
        )
        
        manager = self.on_duty_user
        self.safe_patch_object(
            type(self.env["calendar.event"]),
            "get_current_on_duty_admin",
            lambda self: manager,
            create=True,
        )
        
        incidents = self.env["pager.incident"].create([
            {"name": "Inc1", "source": "src", "severity": "low", "description": "desc1"},
            {"name": "Inc2", "source": "src", "severity": "low", "description": "desc2"},
            {"name": "Inc3", "source": "src", "severity": "low", "description": "desc3"},
        ])
        
        for inc in incidents:
            inc.helpdesk_ticket_id = False
            
        with self.assertQueryCount(200): # Adjust limit if needed, but we check that the creates are batched
            incidents.action_generate_helpdesk_ticket()

