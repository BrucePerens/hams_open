# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

from odoo.exceptions import AccessError
from odoo.tests.common import tagged
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase


@tagged("post_install", "-at_install", "standard")
class TestSesPendingSubmissionAccess(HamsTransactionCase):
    """Bruce 2026-12-20: the raw email of an unmatched sender (ses.webhook.pending_submission) is readable by
    the system and helpdesk groups only, not by every internal user (explain 13, G04)."""

    def _user(self, login, group_xmlids):
        return self.env["res.users"].create({
            "name": login,
            "login": login,
            "email": f"{login}@example.com",
            "group_ids": [(6, 0, [self.env.ref(x).id for x in group_xmlids])],
        })

    def test_only_system_and_helpdesk_read_pending_submissions(self):
        model = self.env["ses.webhook.pending_submission"]
        plain = self.env.ref("zero_sudo.odoo_facility_service_internal")
        helper = self._user("ses_acl_helpdesk", ["hams_helpdesk.group_helpdesk_user"])
        admin = self._user("ses_acl_system", ["base.group_system"])
        with self.assertRaises(AccessError):
            model.with_user(plain).search([])
        model.with_user(helper).search([])
        model.with_user(admin).search([])
        with self.assertRaises(AccessError):
            model.with_user(helper).create({"sender_email": "x@example.com"})
