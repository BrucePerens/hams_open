# -*- coding: utf-8 -*-
# Copyright © Bruce Perens K6BP. All Rights Reserved. This software is proprietary and confidential.
"""A `default_state` in the context must not file a report that is already resolved."""
from odoo.exceptions import AccessError, UserError, ValidationError
from odoo.service.model import call_kw
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase
from odoo.tests.common import tagged


@tagged("post_install", "-at_install")
class TestViolationReportContextDefault(HamsTransactionCase):
    def test_a_context_default_cannot_file_a_report_already_dismissed(self):
        reporter = self.env["res.users"].create(
            {"name": "cdg_reporter", "login": "cdg_reporter", "email": "cdg_reporter@example.com",
             "group_ids": [(6, 0, [self.env.ref("base.group_portal").id])]}
        )
        model = self.env["content.violation.report"].with_user(reporter)
        vals = {"target_url": "/cdg/page", "description": "Not good", "reported_by_user_id": reporter.id}
        try:
            made = model.browse(call_kw(model, "create", [vals], {"context": {"default_state": "dismissed"}}))
        except (AccessError, UserError, ValidationError):
            return
        self.assertEqual(made.state, "new")
