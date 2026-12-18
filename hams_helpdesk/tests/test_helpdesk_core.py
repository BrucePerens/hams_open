# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
import os

from odoo.exceptions import AccessError
from odoo.tests.common import tagged
from odoo.tools import html2plaintext
from odoo.tools.translate import code_translations
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase


@tagged("post_install", "-at_install", "standard")
class TestHelpdeskCore(HamsTransactionCase):

    def setUp(self):
        super().setUp()
        # Provision test roles
        self.manager_partner = self.env["res.partner"].create(
            {
                "name": "Helpdesk Manager Partner",
                "email": "manager@example.com",
            }
        )
        self.manager_user = self.env["res.users"].create(
            {
                "name": "Helpdesk Manager",
                "login": "hd_manager_test",
                "partner_id": self.manager_partner.id,
                "group_ids": [
                    (6, 0, [self.env.ref("hams_helpdesk.group_helpdesk_manager").id])
                ],
            }
        )
        self.portal_partner = self.env["res.partner"].create(
            {
                "name": "Portal Customer Partner",
                "email": "portal@example.com",
            }
        )
        self.portal_user = self.env["res.users"].create(
            {
                "name": "Portal Customer",
                "login": "portal_cust_test",
                "partner_id": self.portal_partner.id,
                "group_ids": [(6, 0, [self.env.ref("base.group_portal").id])],
            }
        )

    def test_silent_exception_note_is_empty_or_names_the_unpaged_count(self):
        # Tests [@ANCHOR: hams_helpdesk:ticket_silent_exception_note]
        Ticket = self.env["hams_helpdesk.ticket"]
        self.assertEqual(Ticket._silent_exception_note(), "")
        self.assertEqual(Ticket.with_context(hams_exception_silent_count=0)._silent_exception_note(), "")
        note = Ticket.with_context(hams_exception_silent_count=7)._silent_exception_note()
        self.assertTrue(note.startswith(" "))
        self.assertIn("7 other server exception tickets", note)

    # Tests [@ANCHOR: hams_helpdesk_calendar_event_calendar_event]
    def test_ticket_name_is_one_line(self):
        """A title with line breaks (portal form, inbound subject) becomes one line: it is copied into mail Subject headers."""
        # Tests [@ANCHOR: COMM_helpdesk_ticket_creation]
        ticket = self.env["hams_helpdesk.ticket"].with_user(self.manager_user).create(
            {"name": "Help\r\nBcc: evil@example.com\n  now", "description": "x"}
        )
        self.assertEqual(ticket.name, "Help Bcc: evil@example.com now")

    def test_01_ticket_creation_and_routing(self):
        """Verify ticket creation routes to on-duty user, subscribes customer, and fires bus toast."""
        # [@ANCHOR: COMM_test_01_ticket_creation_and_routing]

        # Tests [@ANCHOR: helpdesk_ticket_creation]

        # Tests [@ANCHOR: helpdesk_ticket_lifecycle]

        # Tests [@ANCHOR: hams_helpdesk:COMM_get_current_on_duty_admin]

        # Tests [@ANCHOR: hams_helpdesk:COMM_get_upcoming_duty_shifts]

        # Tests [@ANCHOR: hams_helpdesk:COMM_automated_routing_and_notification]

        manager = self.manager_user

        if 'is_pager_duty' in self.env["calendar.event"]._fields:
            self.safe_patch_object(
                type(self.env["calendar.event"]),
                "get_current_on_duty_admin",
                lambda self: manager,
                create=True,
            )
        self.safe_patch_object(
            type(self.env["bus.bus"]), "_sendone", lambda *a, **kw: None, create=True
        )

        ticket = self.env["hams_helpdesk.ticket"].create(
            {
                "name": "Test Outage Incident",
                "description": "<p>System is down</p>",
                "partner_id": self.portal_user.partner_id.id,
            }
        )

        if 'is_pager_duty' in self.env["calendar.event"]._fields:
            self.assertEqual(
                ticket.user_id,
                self.manager_user,
                "Ticket MUST auto-assign to the currently active on-duty manager.",
            )
        else:
            self.assertFalse(
                ticket.user_id,
                "Ticket MUST NOT auto-assign when pager_duty is not installed.",
            )
        self.assertIn(
            self.portal_user.partner_id,
            ticket.message_partner_ids,
            "The reporting Customer MUST be automatically subscribed to their ticket thread for mail-backs.",
        )

    def test_02_shift_handoff_wizard(self):
        """Verify the formal shift handoff transfers ownership and logs the secure history."""
        # [@ANCHOR: test_02_shift_handoff_wizard]

        # Tests [@ANCHOR: helpdesk_shift_handoff]

        # Tests [@ANCHOR: helpdesk_handoff_execution]
        ticket = self.env["hams_helpdesk.ticket"].create(
            {"name": "Handoff Test Ticket", "user_id": self.manager_user.id}
        )

        new_user = self.env["res.users"].create(
            {
                "name": "Next Shift Operator",
                "login": "next_shift_test",
                "group_ids": [
                    (6, 0, [self.env.ref("hams_helpdesk.group_helpdesk_user").id])
                ],
            }
        )

        wizard = self.env["hams_helpdesk.shift_handoff"].create(
            {
                "ticket_id": ticket.id,
                "old_user_id": self.manager_user.id,
                "new_user_id": new_user.id,
                "handoff_notes": "Proceed with DB restart. I have already flushed the Redis cache.",
            }
        )

        # Execute the formal handoff
        # Use a new environment to avoid multi-company search issues during handoff
        wizard.with_company(self.env.company).action_confirm_handoff()

        self.assertEqual(
            ticket.user_id,
            new_user,
            "Ticket ownership MUST instantly transfer to the new shift operator.",
        )

        # Verify the audit log was written to the chatter
        messages = self.env["mail.message"].search(
            [("res_id", "=", ticket.id), ("model", "=", "hams_helpdesk.ticket")],
            limit=100
        )
        audit_trail = " ".join([m.body for m in messages if m.body])
        self.assertIn("Official Shift Handoff Executed", audit_trail)
        self.assertIn("Proceed with DB restart", audit_trail)

    def test_02b_shift_handoff_refuses_a_ticket_the_caller_cannot_write(self):
        """A helpdesk user cannot hand off a ticket assigned to someone else: the wizard writes as the service
        account, so it must check the caller's own access first."""
        # Tests [@ANCHOR: helpdesk_handoff_execution]
        # Tests [@ANCHOR: hams_helpdesk_shift_handoff_shift_handoff_wizard]
        others_ticket = self.env["hams_helpdesk.ticket"].create(
            {"name": "Someone Else's Ticket", "user_id": self.manager_user.id}
        )
        agent = self.env["res.users"].create(
            {
                "name": "Plain Helpdesk Agent",
                "login": "plain_agent_handoff_test",
                "group_ids": [(6, 0, [self.env.ref("hams_helpdesk.group_helpdesk_user").id])],
            }
        )
        wizard = (
            self.env["hams_helpdesk.shift_handoff"]
            .with_user(agent)
            .create(
                {
                    "ticket_id": others_ticket.id,
                    "new_user_id": agent.id,
                    "handoff_notes": "Taking it.",
                }
            )
        )
        with self.assertRaises(AccessError):
            wizard.action_confirm_handoff()
        self.assertEqual(others_ticket.user_id, self.manager_user, "The ticket stays with its assignee.")

    def test_03_portal_security_rules(self):
        """Verify DevSecOps compliance: Portal users can ONLY access their own explicitly owned tickets."""
        # Ensure company context is consistent
        self.portal_user.company_id = self.env.company
        my_ticket = self.env["hams_helpdesk.ticket"].create(
            {
                "name": "My Authorized Ticket",
                "partner_id": self.portal_user.partner_id.id,
                "company_id": self.env.company.id,
            }
        )
        other_ticket = self.env["hams_helpdesk.ticket"].create(
            {
                "name": "Other Confidential Ticket",
                "partner_id": self.manager_user.partner_id.id,
                "company_id": self.env.company.id,
            }
        )

        # Switch ORM execution context to the unprivileged portal user
        Ticket_as_portal = (
            self.env["hams_helpdesk.ticket"]
            .with_user(self.portal_user)
            .with_company(self.env.company)
        )
        visible_tickets = Ticket_as_portal.search([], limit=1000)

        self.assertIn(
            my_ticket,
            visible_tickets,
            "Portal user MUST be able to see their own tickets.",
        )
        self.assertNotIn(
            other_ticket,
            visible_tickets,
            "CRITICAL SECURITY FAILURE: Portal user can see another user's ticket.",
        )

        admin_user = self.env.ref("base.user_admin")
        admin_user.company_id = self.env.company
        Ticket_as_admin = self.env["hams_helpdesk.ticket"].with_user(admin_user).with_company(self.env.company)
        admin_tickets = Ticket_as_admin.search([], limit=1000)
        self.assertIn(my_ticket, admin_tickets, "Admin MUST be able to see all tickets in company.")
        self.assertIn(other_ticket, admin_tickets, "Admin MUST be able to see all tickets in company.")

    def test_04b_stage_mailback_is_in_the_customer_language(self):
        # Tests [@ANCHOR: hams_helpdesk:COMM_helpdesk_no_mailback_on_spam_stage]
        self.env["res.lang"]._activate_lang("fr_FR")
        self.portal_user.partner_id.lang = "fr_FR"
        self.safe_patch_object(
            code_translations,
            "python_translations",
            {("hams_helpdesk", "fr_FR"): {"Ticket Update: %s": "FR mise a jour: %s"}},
        )
        ticket = self.env["hams_helpdesk.ticket"].create(
            {"name": "Lang Mailback", "partner_id": self.portal_user.partner_id.id, "stage": "new"}
        )
        ticket.with_context(lang="en_US").write({"stage": "in_progress"})
        self.assertTrue(
            ticket.message_ids.filtered(lambda m: m.subject == "FR mise a jour: Lang Mailback"),
            "the customer's status mail must be written in the customer's language",
        )

    def test_04_stage_mailback_automation(self):
        """Verify that transitioning a ticket stage fires an automated mail-back to the subscribed customer."""
        ticket = self.env["hams_helpdesk.ticket"].create(
            {
                "name": "Mailback Test",
                "partner_id": self.portal_user.partner_id.id,
                "stage": "new",
            }
        )

        # Transition stage
        ticket.write({"stage": "in_progress"})

        messages = self.env["mail.message"].search(
            [("res_id", "=", ticket.id), ("model", "=", "hams_helpdesk.ticket")],
            limit=100
        )
        mailback_found = any(
            "Your issue has been updated" in (m.body or "") for m in messages
        )

        self.assertTrue(
            mailback_found,
            "A stage transition MUST trigger a mail-back notification to the customer.",
        )

    def test_04e_the_reported_member_of_a_mandatory_report_is_never_mailed_or_subscribed(self):
        # Tests [@ANCHOR: hams_helpdesk:COMM_helpdesk_no_mailback_on_spam_stage]
        # The partner of a mandatory-report ticket is the REPORTED member: a status mail or a follower subscription tells them.
        ticket = self.env["hams_helpdesk.ticket"].create(
            {"name": "Reported Member Mail Test", "partner_id": self.portal_user.partner_id.id,
             "ticket_type": "csam_enticement_trafficking"}
        )
        ticket.write({"stage": "in_progress"})
        partner = self.portal_user.partner_id
        self.assertNotIn(partner, ticket.message_partner_ids)
        self.assertFalse(
            self.env["mail.message"].search([("res_id", "=", ticket.id), ("model", "=", ticket._name),
                                             ("partner_ids", "in", partner.id)]),
            "nothing is addressed to the reported member",
        )
        self.assertFalse(ticket.message_ids.filtered(lambda m: "Your issue has been updated" in (m.body or "")))

    def test_04c_stage_mailback_is_marked_auto_generated_so_autoresponders_do_not_answer_it(self):
        # Tests [@ANCHOR: hams_helpdesk:COMM_helpdesk_mailback_auto_submitted]
        # An out-of-office or ticket-system reply to this mail would come back threaded onto the ticket as a "customer follow-up".
        ticket = self.env["hams_helpdesk.ticket"].create(
            {"name": "Auto Header Test", "partner_id": self.portal_user.partner_id.id, "stage": "new"}
        )
        ticket.write({"stage": "in_progress"})
        message = ticket.message_ids.filtered(lambda m: "Your issue has been updated" in (m.body or ""))
        outgoing = self.env["mail.mail"].search([("mail_message_id", "in", message.ids)])
        self.assertTrue(outgoing, "the status mail must have been queued")
        for mail in outgoing:
            self.assertIn("'Auto-Submitted': 'auto-generated'", mail.headers or "")
            self.assertIn("'X-Auto-Response-Suppress': 'All'", mail.headers or "")

    def test_04b_no_mailback_when_quarantined_as_spam(self):
        # Tests [@ANCHOR: hams_helpdesk:COMM_helpdesk_no_mailback_on_spam_stage]
        # Moving a ticket into "spam" must not mail its From address (the
        # spammer, or a spoofed real customer); moving it back out still does.
        ticket = self.env["hams_helpdesk.ticket"].create(
            {
                "name": "Quarantine Mailback Test",
                "partner_id": self.portal_user.partner_id.id,
                "stage": "new",
            }
        )

        def mailbacks():
            return self.env["mail.message"].search_count(
                [
                    ("res_id", "=", ticket.id),
                    ("model", "=", "hams_helpdesk.ticket"),
                    ("body", "ilike", "Your issue has been updated"),
                ]
            )

        ticket.write({"stage": "spam"})
        self.assertEqual(
            mailbacks(), 0, "Quarantining a ticket as spam must not mail its sender."
        )
        ticket.write({"stage": "new"})
        self.assertEqual(
            mailbacks(), 1, "Recovering a false positive still mails the customer."
        )

    def test_04c_no_assignment_notice_for_a_ticket_created_as_spam(self):
        # Tests [@ANCHOR: hams_helpdesk:COMM_helpdesk_no_assignment_notice_for_spam]
        # The email policy page says quarantined mail pages nobody. A ticket created already in "spam" (the inbound filter does this) is
        # assigned to the on-duty admin like any other, but the assignment email and toast are skipped; a "new" ticket still sends them.
        Ticket = self.env["hams_helpdesk.ticket"]
        assignee = self.env.ref("base.user_admin")

        def notices(ticket):
            return self.env["mail.message"].search_count(
                [
                    ("res_id", "=", ticket.id),
                    ("model", "=", "hams_helpdesk.ticket"),
                    ("body", "ilike", "assigned to you"),
                ]
            )

        spam = Ticket.create({"name": "Quarantined at creation", "stage": "spam", "user_id": assignee.id})
        self.assertEqual(notices(spam), 0, "A ticket created in the spam quarantine must not notify the assignee.")
        real = Ticket.create({"name": "Real at creation", "stage": "new", "user_id": assignee.id})
        self.assertEqual(notices(real), 1, "A new ticket still notifies its assignee.")

    def test_04e_assignment_email_leads_with_the_problem_text(self):
        # Tests [@ANCHOR: hams_helpdesk:assignment_notice_body]
        # Staff must not dig for the problem: the assignment email's body starts with the reporter's text, then the notice.
        assignee = self.env.ref("base.user_admin")
        ticket = self.env["hams_helpdesk.ticket"].create(
            {"name": "Rotator stuck", "description": "<p>The rotator stops at 90 degrees.</p>", "stage": "new", "user_id": assignee.id}
        )
        message = self.env["mail.message"].search(
            [("res_id", "=", ticket.id), ("model", "=", "hams_helpdesk.ticket"), ("body", "ilike", "assigned to you")], limit=1
        )
        text = html2plaintext(message.body).strip()
        self.assertTrue(text.startswith("The rotator stops at 90 degrees."), text)
        self.assertIn("assigned to you", text)
        self.assertLess(text.index("rotator"), text.index("assigned to you"))

    def test_04f_assignment_email_without_description_is_just_the_notice(self):
        assignee = self.env.ref("base.user_admin")
        ticket = self.env["hams_helpdesk.ticket"].create({"name": "No text", "stage": "new", "user_id": assignee.id})
        message = self.env["mail.message"].search(
            [("res_id", "=", ticket.id), ("model", "=", "hams_helpdesk.ticket"), ("body", "ilike", "assigned to you")], limit=1
        )
        self.assertTrue(html2plaintext(message.body).strip().startswith("Helpdesk Ticket #"))

    def test_04g_form_shows_the_problem_text_right_under_the_title(self):
        # Tests [@ANCHOR: hams_helpdesk:view_problem_text]
        arch = self.env.ref("hams_helpdesk.view_hams_helpdesk_ticket_form").arch
        title = arch.index('<field name="name"')
        problem = arch.index('<field name="description"')
        self.assertLess(title, problem)
        self.assertLess(problem, arch.index("<group>"), "the problem text comes before the secondary fields")
        self.assertLess(problem, arch.index("<notebook>"))
        self.assertNotIn('<page string="Description">', arch)

    def test_04d_a_ticket_created_as_spam_sends_no_shift_cc_note(self):
        # Tests [@ANCHOR: hams_helpdesk:COMM_automated_routing_and_notification]
        # The "Shift CC" note mails the admins whose shift starts soon; it was not behind the spam gate and so mailed them about junk.
        Ticket = self.env["hams_helpdesk.ticket"]
        upcoming = self.env["res.users"].create({"name": "Next Shift Admin", "login": "next_shift_admin", "email": "next-shift@example.org"})
        event = self.env["calendar.event"].create(
            {"name": "Upcoming shift", "start": "2030-01-01 10:00:00", "stop": "2030-01-01 12:00:00", "user_id": upcoming.id}
        )
        self.safe_patch_object(type(self.env["calendar.event"]), "get_upcoming_duty_shifts", lambda _self: event, create=True)

        def cc_notes(ticket):
            return self.env["mail.message"].search_count(
                [("res_id", "=", ticket.id), ("model", "=", "hams_helpdesk.ticket"), ("subject", "ilike", "Shift CC")]
            )

        self.assertEqual(cc_notes(Ticket.create({"name": "Junk at creation", "stage": "spam"})), 0)
        self.assertEqual(cc_notes(Ticket.create({"name": "Real at creation", "stage": "new"})), 1, "a real ticket still copies the next shift")

    def test_05_portal_write_restrictions(self):
        """Verify portal users cannot modify administrative fields."""
        # [@ANCHOR: test_05_portal_write_restrictions]

        # Tests [@ANCHOR: helpdesk_micro_privilege]
        ticket = self.env["hams_helpdesk.ticket"].create(
            {
                "name": "Portal Security Test",
                "partner_id": self.portal_user.partner_id.id,
                "stage": "new",
            }
        )

        ticket_as_portal = ticket.with_user(self.portal_user)

        with self.assertRaises(
            AccessError, msg="Portal user MUST NOT be able to change ticket stage."
        ):
            ticket_as_portal.write({"stage": "resolved"})
            self.env.flush_all()

        with self.assertRaises(
            AccessError, msg="Portal user MUST NOT be able to change ticket assignee."
        ):
            ticket_as_portal.write({"user_id": self.manager_user.id})
            self.env.flush_all()

        # Verify they CAN still update description or name if allowed (though usually they shouldn't if it's already created,
        # but let's see current ACLs. CSV says they have write access.)
        ticket_as_portal.write({"description": "Updated description by portal user"})
        self.assertIn("Updated description by portal user", ticket.description)

    def test_05a_portal_may_write_only_the_allow_listed_fields(self):
        """Every stored field of the ticket except the member's own text is refused to a portal user (explain 13 G7)."""
        # Tests [@ANCHOR: COMM_helpdesk_micro_privilege]
        ticket = self.env["hams_helpdesk.ticket"].create(
            {"name": "Allow-list test", "partner_id": self.portal_user.partner_id.id, "stage": "new"}
        )
        as_portal = ticket.with_user(self.portal_user)
        allowed = {"name", "description", "callsign"}
        fields_ = self.env["hams_helpdesk.ticket"]._fields
        stored = [n for n, f in fields_.items() if f.store and not n.startswith("message_") and n not in allowed]
        self.assertIn("stage", stored)
        self.assertIn("ncmec_report_state", stored)
        for name in stored:
            with self.assertRaises(AccessError, msg=f"portal write of {name} must be refused"):
                as_portal.write({name: False})
        as_portal.write({"name": "Renamed", "callsign": "K6BP"})
        self.assertEqual(ticket.name, "Renamed")

    def test_05b_portal_cannot_reassign_partner_id(self):
        # Tests [@ANCHOR: helpdesk_micro_privilege]
        # partner_id belongs in write()'s restricted_fields set,
        # and carries no field-level groups= restriction either. ir.rule's write-time access
        # check validates the domain against the record's CURRENT (pre-write) state, so a
        # portal caller could write partner_id to an arbitrary OTHER partner's id -- the write
        # silently succeeds otherwise (0 errors), removing the ticket from their own portal view and, if that partner is also a portal
        # user, inserting it (with its full history) into a stranger's.
        ticket = self.env["hams_helpdesk.ticket"].create(
            {
                "name": "Partner Reassignment Probe",
                "partner_id": self.portal_user.partner_id.id,
                "stage": "new",
            }
        )
        ticket_as_portal = ticket.with_user(self.portal_user)
        with self.assertRaises(
            AccessError,
            msg="Portal user MUST NOT be able to reassign a ticket to a different partner.",
        ):
            ticket_as_portal.write({"partner_id": self.manager_partner.id})
            self.env.flush_all()

    def test_05d_portal_cannot_set_github_source_url(self):
        # Tests [@ANCHOR: helpdesk_micro_privilege]
        # The webhook dedups on github_source_url; a member must not be able to claim an alert's URL.
        ticket = self.env["hams_helpdesk.ticket"].create(
            {"name": "Source URL Probe", "partner_id": self.portal_user.partner_id.id, "stage": "new"}
        )
        with self.assertRaises(AccessError):
            ticket.with_user(self.portal_user).write({"github_source_url": "https://github.com/x/y/security/dependabot/1"})
            self.env.flush_all()

    def test_05c_portal_cannot_change_ticket_type_or_ncmec_fields(self):
        # Tests [@ANCHOR: helpdesk_micro_privilege]
        # ticket_type, active, and every ncmec_* field
        # except ncmec_report_state/ncmec_legal_hold_applied belong in write()'s
        # restricted_fields, with no field-level groups= of their own. controllers/portal.py's
        # _PORTAL_EXCLUDED_TICKET_TYPES only guards the CREATE path (an HTTP controller, not the
        # model), so an ordinary portal user could submit a normal ticket through the form and
        # then flip it over plain RPC -- into csam_enticement_trafficking (defeating that
        # exclusion), or, on a real report whose partner_id is that same user, out of it, which
        # both hides it from every csam filter/dedup search and drops it into
        # rule_helpdesk_ticket_ai_triage_external_allowlist's ['general','hams_local_relay']
        # domain, exposing the assembled packet to the external Claude-backed triage account.
        ticket = self.env["hams_helpdesk.ticket"].create(
            {
                "name": "Ticket Type Escalation Probe",
                "partner_id": self.portal_user.partner_id.id,
                "stage": "new",
                "ticket_type": "general",
            }
        )
        ticket_as_portal = ticket.with_user(self.portal_user)

        with self.assertRaises(
            AccessError,
            msg="Portal user MUST NOT be able to move a ticket INTO the NCMEC category.",
        ):
            ticket_as_portal.write({"ticket_type": "csam_enticement_trafficking"})
            self.env.flush_all()

        # And the other direction: declassifying a real mandatory-report ticket.
        csam_ticket = self.env["hams_helpdesk.ticket"].create(
            {
                "name": "CSAM Declassification Probe",
                "partner_id": self.portal_user.partner_id.id,
                "stage": "new",
                "ticket_type": "csam_enticement_trafficking",
            }
        )
        csam_as_portal = csam_ticket.with_user(self.portal_user)
        with self.assertRaises(
            AccessError,
            msg="Portal user MUST NOT be able to move a ticket OUT of the NCMEC category.",
        ):
            csam_as_portal.write({"ticket_type": "general"})
            self.env.flush_all()

        with self.assertRaises(
            AccessError,
            msg="Portal user MUST NOT be able to archive a mandatory-report ticket.",
        ):
            csam_as_portal.write({"active": False})
            self.env.flush_all()

        # Every ncmec_* field, not only the two that were already named -- the assembled
        # packet and its evidence pointer carry the same "fabricate or destroy the report
        # trail" risk as ncmec_report_state itself.
        for field_name, value in (
            ("ncmec_report_packet", "rewritten by the reported user"),
            ("ncmec_recording_uuid", "0" * 32),
            ("ncmec_report_reference", "FAKE-REFERENCE-1"),
            ("ncmec_reported_user_id", False),
        ):
            with self.assertRaises(
                AccessError,
                msg=f"Portal user MUST NOT be able to write {field_name}.",
            ):
                csam_as_portal.write({field_name: value})
                self.env.flush_all()

        # Unrestricted fields still work, so this is a targeted narrowing, not a lockout.
        ticket_as_portal.write({"description": "Still writable by the customer"})
        self.assertIn("Still writable by the customer", ticket.description)

    def test_06_callsign_population(self):
        # Tests [@ANCHOR: hams_helpdesk:COMM_onchange_partner_id]
        """Verify the callsign field is automatically populated from the partner."""
        # Use a partner with a callsign
        self.portal_partner.write({"callsign": "K1AAA"})

        ticket = self.env["hams_helpdesk.ticket"].create(
            {"name": "Callsign Test", "partner_id": self.portal_partner.id}
        )

        self.assertEqual(
            ticket.callsign,
            "K1AAA",
            "Callsign MUST be automatically populated from partner if available.",
        )

        # Verify onchange
        ticket_new = self.env["hams_helpdesk.ticket"].new(
            {"partner_id": self.portal_partner.id}
        )
        ticket_new._onchange_partner_id()
        self.assertEqual(
            ticket_new.callsign, "K1AAA", "Callsign MUST be populated via onchange."
        )

    def test_06b_partner_callsign_follows_the_users_callsign_but_keeps_a_manual_one(self):
        # Tests [@ANCHOR: hams_helpdesk:res_partner_compute_callsign]
        """A partner's callsign tracks the callsign of its login user, and a partner whose user has
        none (or that has no user at all) keeps the value typed in by hand."""
        self.portal_user.write({"callsign": "K1SYN"})
        self.assertEqual(self.portal_partner.callsign, "K1SYN")

        # A later change on the user is followed.
        self.portal_user.write({"callsign": "K1NEW"})
        self.assertEqual(self.portal_partner.callsign, "K1NEW")

        # A partner with no login keeps what a support agent typed.
        phone_in = self.env["res.partner"].create({"name": "Phone-in Contact", "callsign": "W1MAN"})
        self.assertEqual(phone_in.callsign, "W1MAN")

        # A user with no callsign does not clobber the partner's manual value.
        quiet_partner = self.env["res.partner"].create({"name": "Quiet Partner", "callsign": "W1KEEP"})
        self.env["res.users"].create(
            {
                "name": "Quiet User",
                "login": "quiet_user_callsign_test",
                "partner_id": quiet_partner.id,
                "group_ids": [(6, 0, [self.env.ref("base.group_portal").id])],
            }
        )
        quiet_partner.invalidate_recordset(["callsign"])
        quiet_partner._compute_callsign()
        self.assertEqual(quiet_partner.callsign, "W1KEEP")

    def test_07_shift_handoff_note_is_internal_not_portal_visible(self):
        # Tests [@ANCHOR: COMM_helpdesk_handoff_execution]
        """action_confirm_handoff() must not post the operator briefing
        (relinquished-by/accepted-by/handoff_notes) without a subtype_xmlid,
        which defaults to the customer-visible
        mail.mt_comment subtype. portal/controllers/portal_thread.py's own
        /mail/chatter_fetch route only excludes messages whose subtype is
        internal, so the briefing -- including any internal-only operator
        context in handoff_notes -- would be visible in the customer's own
        /my/ticket/<id> "Communication History".
        """
        ticket = self.env["hams_helpdesk.ticket"].create(
            {
                "name": "Internal Note Leak Test",
                "user_id": self.manager_user.id,
                "partner_id": self.portal_user.partner_id.id,
            }
        )
        new_user = self.env["res.users"].create(
            {
                "name": "Handoff Recipient",
                "login": "handoff_internal_test",
                "group_ids": [
                    (6, 0, [self.env.ref("hams_helpdesk.group_helpdesk_user").id])
                ],
            }
        )
        wizard = self.env["hams_helpdesk.shift_handoff"].create(
            {
                "ticket_id": ticket.id,
                "old_user_id": self.manager_user.id,
                "new_user_id": new_user.id,
                "handoff_notes": "Internal-only: escalation contact is the NOC pager.",
            }
        )
        wizard.with_company(self.env.company).action_confirm_handoff()

        handoff_message = self.env["mail.message"].search(
            [
                ("res_id", "=", ticket.id),
                ("model", "=", "hams_helpdesk.ticket"),
                ("body", "like", "Official Shift Handoff Executed"),
            ],
            limit=1,
        )
        self.assertTrue(handoff_message, "Expected the handoff message to be posted.")
        self.assertTrue(
            handoff_message.subtype_id.internal,
            "Shift handoff briefings contain internal-only operator context "
            "and MUST be posted with an internal subtype (mail.mt_note), or "
            "they leak into the customer's own portal ticket thread.",
        )

    def test_08_assignment_notice_is_internal_not_portal_visible(self):
        # Tests [@ANCHOR: hams_helpdesk:COMM_automated_routing_and_notification]
        """The "assigned to you" notice
        posted by _automated_routing_and_notification() needs a subtype_xmlid
        too, or it defaults to the same customer-visible subtype -- unlike
        its own sibling "Shift CC" message a few lines later, which
        uses mail.mt_note.
        """
        ticket = self.env["hams_helpdesk.ticket"].create(
            {
                "name": "Assignment Internal Test",
                "partner_id": self.portal_user.partner_id.id,
                "user_id": self.manager_user.id,
            }
        )
        assign_message = self.env["mail.message"].search(
            [
                ("res_id", "=", ticket.id),
                ("model", "=", "hams_helpdesk.ticket"),
                ("body", "like", "assigned to you"),
            ],
            limit=1,
        )
        self.assertTrue(assign_message, "Expected an assignment notification message.")
        self.assertTrue(
            assign_message.subtype_id.internal,
            "The internal assignment notice MUST NOT use the default "
            "customer-visible subtype, or it leaks the ticket's internal "
            "assignment state onto the customer's own portal thread.",
        )

    def test_view_rendering(self):
        """Verify views render correctly without syntax errors."""
        # Tests [@ANCHOR: helpdesk_shift_handoff]

        # Tests [@ANCHOR: helpdesk_ticket_lifecycle]
        self.env["hams_helpdesk.shift_handoff"].get_view(
            view_id=self.env.ref(
                "hams_helpdesk.view_hams_helpdesk_shift_handoff_form"
            ).id
        )
        self.env["hams_helpdesk.ticket"].get_view(
            view_id=self.env.ref("hams_helpdesk.view_hams_helpdesk_ticket_pivot").id
        )

    def test_ticket_number_is_shown_in_the_list_and_the_form(self):
        """The record id is the ticket number that incident notes and e-mails quote, so the operator
        list and form must show it."""
        # Tests [@ANCHOR: hams_helpdesk:COMM_helpdesk_ticket_list]
        # Tests [@ANCHOR: hams_helpdesk:COMM_helpdesk_ticket_form]
        Ticket = self.env["hams_helpdesk.ticket"].with_user(self.manager_user)
        lists = Ticket.get_view(self.env.ref("hams_helpdesk.view_hams_helpdesk_ticket_list").id)
        self.assertIn('name="id"', lists["arch"])
        form = Ticket.get_view(self.env.ref("hams_helpdesk.view_hams_helpdesk_ticket_form").id)
        self.assertIn('name="id"', form["arch"])

    def test_bug_dynamic_selection(self):
        """Verify dynamic stage selection conversion does not crash."""
        ticket = self.env["hams_helpdesk.ticket"].create({
            "name": "Dynamic Stage Test",
            "partner_id": self.portal_user.partner_id.id,
            "stage": "new",
        })
        
        # Patch selection to be a callable to simulate dynamic selection
        self.safe_patch_object(
            self.env["hams_helpdesk.ticket"]._fields["stage"],
            "selection",
            lambda *args: [("new", "New"), ("in_progress", "In Progress"), ("resolved", "Resolved"), ("closed", "Closed")]
        )
        
        # Transition stage to trigger the mailback code
        ticket.write({"stage": "in_progress"})
        
        messages = self.env["mail.message"].search(
            [("res_id", "=", ticket.id), ("model", "=", "hams_helpdesk.ticket")],
            limit=100
        )
        mailback_found = any("Your issue has been updated" in (m.body or "") for m in messages)
        self.assertTrue(mailback_found)

    def test_bug_xss_shift_handoff(self):
        """Verify shift handoff notes are HTML escaped to prevent XSS."""
        ticket = self.env["hams_helpdesk.ticket"].create(
            {"name": "XSS Test Ticket", "user_id": self.manager_user.id}
        )

        new_user = self.env["res.users"].create(
            {
                "name": "XSS Shift Operator",
                "login": "xss_shift_test",
                "group_ids": [(6, 0, [self.env.ref("hams_helpdesk.group_helpdesk_user").id])],
            }
        )

        wizard = self.env["hams_helpdesk.shift_handoff"].create(
            {
                "ticket_id": ticket.id,
                "old_user_id": self.manager_user.id,
                "new_user_id": new_user.id,
                "handoff_notes": "<script>alert('xss')</script>",
            }
        )

        wizard.with_company(self.env.company).action_confirm_handoff()

        messages = self.env["mail.message"].search(
            [("res_id", "=", ticket.id), ("model", "=", "hams_helpdesk.ticket")],
            limit=100
        )
        audit_trail = " ".join([m.body for m in messages if m.body])
        self.assertNotIn("<script>alert", audit_trail, "Handoff notes MUST be escaped.")
        self.assertIn("&lt;script&gt;alert", audit_trail, "Handoff notes MUST be escaped.")

    def test_bug_dependency_crash(self):
        """Verify ticket creation doesn't crash when pager_duty isn't installed."""
        # Un-patch if there's any global mock, or just run directly
        # Since we don't mock get_current_on_duty_admin in this test, it will use the real one.
        # If pager_duty is not installed, it MUST NOT raise AttributeError and fail the test.
        ticket = self.env["hams_helpdesk.ticket"].create({
            "name": "Crash Test Ticket",
            "partner_id": self.portal_user.partner_id.id,
        })
        self.assertTrue(ticket.id)

    # Tests [@ANCHOR: COMM_helpdesk_handoff_execution]
    def test_helpdesk_handoff_execution(self):
        ticket = self.env["hams_helpdesk.ticket"].create({"name": "Handoff note visibility", "user_id": self.manager_user.id})
        new_user = self.env["res.users"].create(
            {"name": "Next Op", "login": "next_op_exec", "group_ids": [(6, 0, [self.env.ref("hams_helpdesk.group_helpdesk_user").id])]}
        )
        wizard = self.env["hams_helpdesk.shift_handoff"].create(
            {"ticket_id": ticket.id, "old_user_id": self.manager_user.id, "new_user_id": new_user.id, "handoff_notes": "internal-only context"}
        )
        action = wizard.action_confirm_handoff()
        self.assertEqual(action, {"type": "ir.actions.act_window_close"})
        note = self.env["mail.message"].search(
            [("res_id", "=", ticket.id), ("model", "=", "hams_helpdesk.ticket"), ("body", "ilike", "internal-only context")]
        )
        self.assertEqual(len(note), 1)
        self.assertEqual(note.subtype_id, self.env.ref("mail.mt_note"), "the briefing must stay off the customer's portal thread")
        self.assertIn(new_user.partner_id, note.partner_ids)
        self.assertIn("Helpdesk Manager", note.body, "the relinquishing operator is named")

    # Tests [@ANCHOR: COMM_helpdesk_ticket_lifecycle]
    def test_helpdesk_ticket_lifecycle(self):
        ticket = self.env["hams_helpdesk.ticket"].create({"name": "Lifecycle", "partner_id": self.portal_user.partner_id.id})
        self.assertEqual(ticket.stage, "new")
        for stage in ("in_progress", "resolved", "closed"):
            ticket.write({"stage": stage})
            self.assertEqual(ticket.stage, stage)

    # Tests [@ANCHOR: COMM_helpdesk_ticket_creation]
    def test_helpdesk_ticket_creation(self):
        ticket = self.env["hams_helpdesk.ticket"].create(
            {"name": "Caller cannot pre-judge triage", "triage_verdict": "real", "triage_verdict_source": "agent", "notify_state": "suppressed"}
        )
        self.assertFalse(ticket.triage_verdict, "create() strips the triage verdict fields the caller supplied")
        self.assertFalse(ticket.triage_verdict_source)
        self.assertEqual(ticket.notify_state, "sent", "a caller cannot suppress the assignment notice")
        self.assertEqual(ticket.stage, "new")

    # Tests [@ANCHOR: COMM_helpdesk_micro_privilege]
    def test_helpdesk_micro_privilege(self):
        ticket = self.env["hams_helpdesk.ticket"].create({"name": "Mine", "partner_id": self.portal_user.partner_id.id})
        as_portal = ticket.with_user(self.portal_user)
        for vals in ({"stage": "closed"}, {"user_id": self.portal_user.id}, {"partner_id": self.manager_partner.id}, {"ncmec_report_state": "report_confirmed"}):
            with self.subTest(vals=vals), self.assertRaises(AccessError):
                as_portal.write(vals)
        self.assertEqual((ticket.stage, ticket.partner_id), ("new", self.portal_user.partner_id))

    # Tests [@ANCHOR: COMM_helpdesk_shift_handoff]
    def test_helpdesk_shift_handoff(self):
        ticket = self.env["hams_helpdesk.ticket"].create({"name": "Open wizard", "user_id": self.manager_user.id})
        action = ticket.action_shift_handoff()
        self.assertEqual(action["res_model"], "hams_helpdesk.shift_handoff")
        self.assertEqual(action["target"], "new")
        self.assertEqual(action["context"], {"default_ticket_id": ticket.id, "default_old_user_id": self.manager_user.id})
        self.assertEqual(ticket.user_id, self.manager_user, "opening the wizard changes nothing")
        unassigned = self.env["hams_helpdesk.ticket"].create({"name": "No owner"})
        unassigned.user_id = False
        self.assertFalse(unassigned.action_shift_handoff()["context"]["default_old_user_id"])

    def test_portal_templates_use_theme_aware_surfaces(self):
        """The ticket card header must follow the page's light or dark mode: a fixed bg-light stays
        white under data-bs-theme=dark; bg-body-tertiary follows it."""
        path = os.path.join(os.path.dirname(__file__), "..", "views", "portal_templates.xml")
        with open(path, encoding="utf-8") as f:
            xml = f.read()
        self.assertNotIn("bg-light", xml)
        self.assertNotIn("bg-white", xml)
        self.assertIn("bg-body-tertiary", xml)

    # Tests [@ANCHOR: COMM_helpdesk_portal_close]
    def test_helpdesk_portal_close(self):
        ticket = self.env["hams_helpdesk.ticket"].create({"name": "Close me", "partner_id": self.portal_user.partner_id.id})
        stranger = self.env["res.users"].create(
            {"name": "Stranger", "login": "portal_stranger_close", "group_ids": [(6, 0, [self.env.ref("base.group_portal").id])]}
        )
        with self.assertRaises(AccessError):
            ticket.with_user(stranger).action_portal_close()
        self.assertEqual(ticket.stage, "new")
        ticket.with_user(self.portal_user).action_portal_close()
        self.assertEqual(ticket.stage, "closed")
        self.assertIn("Ticket closed by customer.", ticket.message_ids.mapped("body")[0])

    # Tests [@ANCHOR: COMM_helpdesk_portal_close]
    def test_portal_close_cannot_take_a_ticket_out_of_spam_quarantine(self):
        ticket = self.env["hams_helpdesk.ticket"].create(
            {"name": "Quarantined", "partner_id": self.portal_partner.id, "stage": "spam"}
        )
        ticket._triage_record_verdict("spam", "rules said so", "rules")
        ticket.with_user(self.portal_user).action_portal_close()
        self.assertEqual(ticket.stage, "spam")
        self.assertFalse(ticket.triage_overridden)
        # An ordinary ticket still closes.
        normal = self.env["hams_helpdesk.ticket"].create(
            {"name": "Normal", "partner_id": self.portal_partner.id}
        )
        normal.with_user(self.portal_user).action_portal_close()
        self.assertEqual(normal.stage, "closed")

    # An admin may reach for unlink() to get a ticket out
    # of the way when there is no button-shaped alternative -- and group_helpdesk_user (an ordinary
    # staff agent) has no unlink access on this model at all, so for that whole class of
    # caller the stage statusbar click would be the ONLY way to close a ticket without action_close(). Uses a staff_user with ONLY group_helpdesk_user (not manager) specifically to
    # prove action_close() reaches the caller who actually lacked unlink rights, not just an admin who
    # already had another way out.
    # Tests [@ANCHOR: hams_helpdesk:COMM_helpdesk_action_close]
    def test_action_close_sets_stage_and_is_usable_by_non_manager_staff(self):
        staff_partner = self.env["res.partner"].create(
            {"name": "Helpdesk Staff Partner", "email": "staff@example.com"}
        )
        staff_user = self.env["res.users"].create(
            {
                "name": "Helpdesk Staff",
                "login": "hd_staff_action_close_test",
                "partner_id": staff_partner.id,
                "group_ids": [
                    (6, 0, [self.env.ref("hams_helpdesk.group_helpdesk_user").id])
                ],
            }
        )
        self.assertFalse(
            staff_user.has_group("hams_helpdesk.group_helpdesk_manager"),
            "This test must exercise a caller who lacks unlink rights, not a manager who "
            "already had another way to get rid of a ticket.",
        )
        ticket = self.env["hams_helpdesk.ticket"].create(
            {
                "name": "Action Close Test Ticket",
                "partner_id": self.portal_user.partner_id.id,
                "stage": "in_progress",
            }
        )

        ticket.with_user(staff_user).action_close()

        self.assertEqual(ticket.stage, "closed")
        # The pre-existing write() hook (not new code this button adds) posts the
        # customer-facing mailback the same way a direct statusbar click already would --
        # proving this button changes nothing about who gets notified, only how the action
        # is reached.
        messages = self.env["mail.message"].search(
            [("res_id", "=", ticket.id), ("model", "=", "hams_helpdesk.ticket")], limit=100
        )
        self.assertTrue(
            any("Your issue has been updated" in (m.body or "") for m in messages),
            "Closing via action_close() must still trigger the ordinary stage-change "
            "customer mailback.",
        )

        # Calling it again once already closed must be a harmless no-op, not a second
        # redundant write/mailback.
        message_count_before = len(messages)
        ticket.with_user(staff_user).action_close()
        self.assertEqual(ticket.stage, "closed")
        messages_after = self.env["mail.message"].search(
            [("res_id", "=", ticket.id), ("model", "=", "hams_helpdesk.ticket")], limit=100
        )
        self.assertEqual(
            len(messages_after),
            message_count_before,
            "Calling action_close() on an already-closed ticket must not post a second "
            "mailback.",
        )

    # This is exactly the class of bug the button itself fixes, verified the same way: a
    # method that works perfectly when called directly is invisible to a real user if no
    # button actually renders it. get_view() proves the button node is really in the
    # rendered form arch, not just that action_close() itself behaves correctly in isolation.
    # Tests [@ANCHOR: hams_helpdesk:COMM_helpdesk_action_close]
    def test_action_close_button_is_present_on_the_ticket_form(self):
        view = self.env["hams_helpdesk.ticket"].get_view(
            view_id=self.env.ref("hams_helpdesk.view_hams_helpdesk_ticket_form").id
        )
        self.assertIn(
            'name="action_close"',
            view["arch"],
            "The Close Ticket button must actually be present on the backend ticket form, "
            "not just exist as a callable method nothing renders.",
        )
