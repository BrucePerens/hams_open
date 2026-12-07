# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
"""A member cannot close, from one website, a ticket that belongs to another website: the ticket page already refuses it."""
import re

from odoo.addons.zero_sudo.tests.common import HamsHttpCase
from odoo.tests.common import tagged


@tagged("post_install", "-at_install")
class TestPortalCloseOtherWebsite(HamsHttpCase):
    # Tests [@ANCHOR: hams_helpdesk:COMM_portal_ticket_close]
    def test_a_ticket_of_another_website_is_not_closed_from_this_one(self):
        portal = self.env.ref("base.group_portal")
        member = self.env["res.users"].create(
            {"name": "Site Member", "login": "helpdesk_site_member", "password": "helpdesk_site_member",
             "group_ids": [(6, 0, [portal.id])]})
        mine = self.env["hams_helpdesk.ticket"].create(
            {"name": "Site Mine", "description": "<p>x</p>", "partner_id": member.partner_id.id})
        elsewhere = self.env["hams_helpdesk.ticket"].create(
            {"name": "Site Elsewhere", "description": "<p>x</p>", "partner_id": member.partner_id.id,
             "website_id": self.env["website"].create({"name": "Close Other Site"}).id})
        self.authenticate("helpdesk_site_member", "helpdesk_site_member")
        csrf = re.search(r'name="csrf_token"\s+value="([^"]+)"', self.url_open("/my/ticket/%s" % mine.id).text).group(1)
        response = self.url_open("/my/ticket/%s/close" % elsewhere.id, data={"csrf_token": csrf}, allow_redirects=False)
        self.assertTrue(response.headers["Location"].endswith("/my"), response.headers["Location"])
        elsewhere.invalidate_recordset()
        self.assertNotEqual(elsewhere.stage, "closed")
