# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""``zero_sudo.data.failure`` on its own: what it does without a ticket system, and that it never raises."""

from odoo.tests.common import tagged

from odoo.addons.zero_sudo.models.data_failure import ZeroSudoDataFailure
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase


@tagged("post_install", "-at_install")
class TestDataFailureBase(HamsTransactionCase):
    def test_without_a_ticket_system_it_logs_an_error(self):
        # Tests [@ANCHOR: zero_sudo:data_failure_open_ticket]
        model = self.env["zero_sudo.data.failure"]
        with self.assertLogs("zero_sudo.data_failure", level="ERROR") as logs:
            self.assertFalse(ZeroSudoDataFailure._open_ticket(model, "zero_sudo.test.save", "row missing", None, 1))
        self.assertIn("zero_sudo.test.save", logs.output[0])

    def test_data_failure_never_raises(self):
        # [@ANCHOR: zero_sudo:test_data_failure_never_raises]
        # Tests [@ANCHOR: zero_sudo:data_failure_report]
        def broken(model, site, problem, exc, uid):
            raise RuntimeError("ticket system broken")

        self.safe_patch_object(type(self.env["zero_sudo.data.failure"]), "_open_ticket", new=broken)
        with self.assertLogs("zero_sudo.data_failure", level="ERROR") as logs:
            self.assertFalse(self.env["zero_sudo.data.failure"]._report("zero_sudo.test.save", "row missing"))
        self.assertIn("ticket system broken", "\n".join(logs.output))
