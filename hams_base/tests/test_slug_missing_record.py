# -*- coding: utf-8 -*-
# This file is part of hams_open, an open source module.
# License: AGPL-3.0
from types import SimpleNamespace

from werkzeug.exceptions import NotFound

from odoo.addons.http_routing.models.ir_http import IrHttp as IrHttpRouting
from odoo.tests import tagged
from odoo.addons.http_routing.tests.common import MockRequest

from odoo.addons.zero_sudo.tests.common import HamsTransactionCase


@tagged("post_install", "-at_install")
class TestSlugOfMissingRecord(HamsTransactionCase):

    def test_slug_of_missing_record_is_404(self):
        # [@ANCHOR: hams_base:test_slug_of_missing_record_is_404]
        # Tests [@ANCHOR: hams_base:slug_of_missing_record_is_404]
        mock = self.safe_patch_object(IrHttpRouting, "_pre_dispatch")
        mock.side_effect = ValueError("Cannot slug non-existent record event.event()")
        # A matched route inside a request: with hams_helpdesk installed its _pre_dispatch stores rule.rule on the request, so
        # (None, {}) with no request crashed there.
        rule = SimpleNamespace(rule="/event/<slug>")
        with MockRequest(self.env), self.assertRaises(NotFound):
            self.env["ir.http"]._pre_dispatch(rule, {})
        # Any other ValueError is not hidden.
        mock.side_effect = ValueError("something else")
        with MockRequest(self.env), self.assertRaises(ValueError):
            self.env["ir.http"]._pre_dispatch(rule, {})
