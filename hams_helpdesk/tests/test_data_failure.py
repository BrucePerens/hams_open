# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""``zero_sudo.data.failure`` turns a swallowed read or write failure into one counted ticket."""

from odoo import fields
from odoo.tests.common import tagged

from odoo.addons.hams_helpdesk.models import exception_fingerprint as reporter

from .test_exception_tickets import ExceptionTicketCase

SITE = "hams_helpdesk.test.load_profile"


@tagged("post_install", "-at_install")
class TestDataFailure(ExceptionTicketCase):
    def fail_once(self, exc=None, **kwargs):
        self.env.flush_all()
        written = self.env["zero_sudo.data.failure"]._report(SITE, "profile row missing", exc=exc, **kwargs)
        self.env.invalidate_all()
        return written

    def test_data_failure_opens_one_counted_ticket(self):
        # Tests [@ANCHOR: hams_helpdesk:data_failure_open_ticket]
        # Tests [@ANCHOR: zero_sudo:data_failure_report]
        self.clock(1000.0)
        self.assertTrue(self.fail_once())
        self.assertFalse(self.fail_once())
        self.clock(1100.0)
        self.fingerprints().last_written_at = fields.Datetime.now() - reporter.timedelta(seconds=120)
        self.assertTrue(self.fail_once())
        row = self.fingerprints()
        self.assertEqual(len(row), 1)
        self.assertEqual(row.source, "data")
        self.assertEqual(row.occurrence_count, 3)
        self.assertEqual(self.Ticket.search_count([]), 1)
        self.assertIn("Data failure: profile row missing", row.ticket_id.name)

    def test_member_is_linked_and_nothing_else_personal(self):
        # Tests [@ANCHOR: hams_helpdesk:data_failure_open_ticket]
        member = self.env["res.users"].create(
            {"name": "Data Failure Member", "login": "datafail@example.com", "email": "datafail@example.com"}
        )
        exc = self.caught(int, "K6BP datafail@example.com")
        self.assertTrue(self.fail_once(exc=exc, uid=member.id))
        row = self.fingerprints()
        self.assertEqual(row.last_member_id, member)
        self.assertEqual(row.exc_type, "builtins.ValueError")
        text = f"{row.ticket_id.name} {row.ticket_id.description} {row.samples_json}"
        for secret in ("datafail@example.com", "K6BP datafail", "Data Failure Member"):
            self.assertNotIn(secret, text)

    def test_failure_to_write_the_ticket_logs_an_error_and_does_not_recurse(self):
        # Tests [@ANCHOR: hams_helpdesk:data_failure_open_ticket]
        def broken(*args, **kwargs):
            self.assertFalse(self.env["zero_sudo.data.failure"]._report(SITE, "nested"))
            raise RuntimeError("no database")

        self.safe_patch_object(reporter, "_write_report", new=broken)
        with self.assertLogs("hams_helpdesk.exception_reporter", level="ERROR") as logs:
            self.assertFalse(self.fail_once())
        self.assertEqual(len(logs.records), 1)

    def test_new_data_tickets_are_capped_per_hour(self):
        # Tests [@ANCHOR: hams_helpdesk:data_failure_open_ticket]
        self.safe_patch_object(reporter, "DATA_NEW_TICKETS_PER_HOUR", new=2)
        for letter in "abc":
            self.env.flush_all()
            self.env["zero_sudo.data.failure"]._report(f"hams_helpdesk.test.{letter}", "row missing")
            self.env.invalidate_all()
        self.assertEqual(len(self.fingerprints()), 3)
        self.assertEqual(self.Ticket.search_count([]), 2)
