# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""A report filed by a simultaneous request is rerun (ConcurrencyError), not a database error.

The other request's row is already there but this request's snapshot cannot see it, so the dedupe search is patched
to find nothing and the create meets the UNIQUE constraint."""
from types import SimpleNamespace

from odoo.addons.zero_sudo.tests.common import HamsTransactionCase
from odoo.exceptions import ConcurrencyError
from odoo.tests.common import tagged


@tagged("post_install", "-at_install")
class TestReportCreateRace(HamsTransactionCase):
    # Tests [@ANCHOR: content_moderation:create_guest_dedupe]
    def test_guest_report_lost_to_a_simultaneous_request_is_rerun(self):
        Report = self.env["content.violation.report"]
        guest = SimpleNamespace(env=SimpleNamespace(user=self.env.ref("base.public_user")))
        self.safe_patch("odoo.addons.content_moderation.models.content_violation_report.request", guest)
        ip = self.safe_patch_object(type(self.env["zero_sudo.security.utils"]), "_get_trusted_client_ip")
        ip.return_value = "203.0.113.5"
        Report.create({"target_url": "/forum/post/9", "description": "spam"})
        self.safe_patch_object(type(Report), "search", return_value=Report.browse())
        with self.assertRaises(ConcurrencyError):
            Report.create({"target_url": "/forum/post/9", "description": "spam"})
