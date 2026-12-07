# SPDX-License-Identifier: AGPL-3.0-or-later
# -*- coding: utf-8 -*-
"""The privacy policy says a reporter's identity is kept from the content owner (best effort). The rule is
`content_violation_report_user_rule`: a portal user reads only the reports they filed themselves.
docs/explain/privacy-and-minors.md, gap G10."""
from odoo.exceptions import AccessError
from odoo.tests import tagged
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase


@tagged("post_install", "-at_install")
class TestReportReporterShielding(HamsTransactionCase):
    def _assert_blind(self, who, report, reporter):
        as_who = self.env["content.violation.report"].with_user(who)
        self.assertFalse(as_who.search([("id", "=", report.id)]), who.login)
        self.assertFalse(as_who.search([("reported_by_user_id", "=", reporter.id)]), who.login)
        with self.assertRaises(AccessError, msg=who.login):
            report.with_user(who).read(["reported_by_user_id", "reported_by_email", "description"])

    # [@ANCHOR: test_content_owner_cannot_read_the_report_about_their_content]
    def test_content_owner_cannot_read_the_report_about_their_content(self):
        # Tests [@ANCHOR: content_moderation_content_violation_report_content_violation_report]
        portal = self.env.ref("base.group_portal")
        owner, reporter, bystander = (
            self.env["res.users"].create(
                {"name": name, "login": login, "email": login + "@example.com", "group_ids": [(6, 0, [portal.id])]}
            )
            for name, login in (("Shield Owner", "shield_owner"), ("Shield Reporter", "shield_reporter"), ("Shield Bystander", "shield_bystander"))
        )
        report = self.env["content.violation.report"].create(
            {"target_url": "/shield/page", "description": "Shield test report", "content_owner_id": owner.id,
             "reported_by_user_id": reporter.id}
        )
        Report = self.env["content.violation.report"]
        self._assert_blind(owner, report, reporter)
        self._assert_blind(bystander, report, reporter)
        own = Report.with_user(reporter).search([("id", "=", report.id)])
        self.assertEqual(own, report, "the reporter still reads their own report")
        self.assertEqual(own.reported_by_user_id, reporter)
