# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
# -*- coding: utf-8 -*-
"""The triage agent's recurrence lookup: other server-exception tickets with the same exception, frame and module.

Tickets 170 and 201 (2026-12-01) were the same SerializationFailure in website_visitor._upsert_visitor on two routes, so
two fingerprints; the agent saw only 201's one occurrence and called it a one-off."""
from odoo.exceptions import AccessError
from odoo.tests.common import tagged
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase

EXC = "psycopg2.errors.SerializationFailure"
FRAME = "odoo.addons.website.models.website_visitor:257 in _upsert_visitor"


@tagged("post_install", "-at_install", "standard")
class TestTriageRelatedExceptions(HamsTransactionCase):
    # Tests [@ANCHOR: hams_helpdesk:mcp_related_exceptions]

    def setUp(self):
        super().setUp()
        self.agent_uid = self.env["zero_sudo.security.utils"]._get_service_uid("hams_helpdesk.user_ai_triage_service")
        self.Ticket = self.env["hams_helpdesk.ticket"]
        self.Fingerprint = self.env["hams_helpdesk.exception.fingerprint"]

    def _exception(self, route, count, first, exc=EXC, frame=FRAME, module="website", ticket_type="server_exception"):
        ticket = self.Ticket.create({"name": f"Server exception at {route}", "ticket_type": ticket_type})
        self.Fingerprint.create({
            "name": f"{exc} at {route}", "fingerprint": f"{exc}{frame}{module}{route}", "exc_type": exc, "frame": frame,
            "module": module, "route": route, "source": "http", "occurrence_count": count,
            "first_seen": first, "last_seen": first, "ticket_id": ticket.id,
        })
        return ticket

    def test_same_exception_and_frame_on_another_route_is_listed_with_counts(self):
        earlier = self._exception("/event", 4, "2026-11-19 13:28:25")
        later = self._exception("/event/<event>/register", 1, "2026-12-01 01:34:24")
        self._exception("/blog", 9, "2026-11-01 00:00:00", frame="odoo.addons.website.models.other:1 in f")
        rows = later.with_user(self.agent_uid).mcp_related_exceptions()
        self.assertEqual([r["ticket_id"] for r in rows], [earlier.id, later.id])
        self.assertEqual([r["this_ticket"] for r in rows], [False, True])
        self.assertEqual(rows[0]["occurrences"], 4)
        self.assertEqual(rows[0]["first_seen"], "2026-11-19 13:28:25")
        self.assertEqual(rows[0]["ticket_stage"], "new")
        # Ids, counts, times and stages only: no route, frame or trace text reaches the model through this lookup.
        self.assertEqual(
            set(rows[0]), {"ticket_id", "this_ticket", "ticket_stage", "source", "occurrences", "first_seen", "last_seen"}
        )

    def test_a_ticket_with_no_fingerprint_has_no_related_rows(self):
        ticket = self.Ticket.create({"name": "A member's question", "ticket_type": "general"})
        self.assertEqual(ticket.with_user(self.agent_uid).mcp_related_exceptions(), [])

    def test_a_customer_cannot_call_it(self):
        ticket = self._exception("/event", 1, "2026-11-19 13:28:25")
        portal = self.env["res.users"].create({
            "name": "Portal related", "login": "portal_related_exc",
            "group_ids": [(6, 0, [self.env.ref("base.group_portal").id])],
        })
        with self.assertRaises(AccessError):
            ticket.with_user(portal).mcp_related_exceptions()
