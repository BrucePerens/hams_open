# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
# -*- coding: utf-8 -*-
"""WCAG 1.3.5 Identify Input Purpose: the report-a-violation form's reporter e-mail control, in the modal every page carries for a
guest, carries autocomplete="email", so a browser can fill it."""
from lxml import html

from odoo.addons.zero_sudo.tests.common import HamsHttpCase
from odoo.tests.common import tagged


@tagged("post_install", "-at_install")
class TestReportFormAutocomplete(HamsHttpCase):
    def test_guest_report_email_carries_its_input_purpose(self):
        page = html.fromstring(self.url_open("/contactus").content)
        fields = page.xpath("//div[@id='reportViolationModal']//input[@name='email']")
        self.assertTrue(fields, "no report-a-violation e-mail control in the page footer")
        self.assertEqual(fields[0].get("autocomplete"), "email")

    def test_standalone_report_page_email_carries_its_input_purpose(self):
        page = html.fromstring(self.url_open("/website/report_violation?url=/contactus").content)
        fields = page.xpath("//form//input[@name='email']")
        self.assertTrue(fields, "no e-mail control on the standalone report page")
        self.assertEqual(fields[0].get("autocomplete"), "email")
