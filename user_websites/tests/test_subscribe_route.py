# SPDX-License-Identifier: AGPL-3.0-or-later
import odoo
from odoo.tests.common import tagged
from odoo.addons.zero_sudo.tests.common import HamsHttpCase


@tagged("post_install", "-at_install")
class TestSubscribeRoute(HamsHttpCase):
    """POST /<slug>/subscribe: adds the caller as a follower, for a member site and a group site, and refuses the rest."""

    def setUp(self):
        super().setUp()
        groups = [(6, 0, [self.env.ref("base.group_portal").id, self.env.ref("user_websites.group_user_websites_user").id])]
        self.owner = self.env["res.users"].create(
            {"name": "Sub Owner", "login": "sub_owner", "email": "sub_owner@example.com", "website_slug": "sub-owner", "group_ids": groups}
        )
        self.reader = self.env["res.users"].create(
            {"name": "Sub Reader", "login": "sub_reader", "email": "sub_reader@example.com", "website_slug": "sub-reader", "group_ids": groups}
        )
        self.group = self.env["user.websites.group"].create({"name": "Sub Group", "website_slug": "sub-group"})

    def _subscribe(self, slug):
        return self.url_open(f"/{slug}/subscribe", data={"csrf_token": odoo.http.Request.csrf_token(self)}, method="POST")

    def _followers(self, record):
        record.invalidate_recordset(["message_follower_ids"])
        return record.message_follower_ids.partner_id

    def test_member_site_gains_the_follower(self):
        # Tests [@ANCHOR: UX_SUBSCRIBE]
        self.assertNotIn(self.reader.partner_id, self._followers(self.owner.partner_id))
        self.authenticate(self.reader.login, self.reader.login)
        response = self._subscribe("sub-owner")
        self.assertEqual(response.status_code, 200)
        self.assertEqual(response.json(), {"success": True})
        self.assertIn(self.reader.partner_id, self._followers(self.owner.partner_id))

    def test_group_site_gains_the_follower(self):
        # Tests [@ANCHOR: UX_SUBSCRIBE]
        self.authenticate(self.reader.login, self.reader.login)
        response = self._subscribe("sub-group")
        self.assertEqual(response.status_code, 200)
        self.assertIn(self.reader.partner_id, self._followers(self.group))

    def test_unknown_slug_is_404(self):
        # Tests [@ANCHOR: UX_SUBSCRIBE]
        self.authenticate(self.reader.login, self.reader.login)
        self.assertEqual(self._subscribe("no-such-site-anywhere").status_code, 404)

    def test_suspended_group_site_is_404_and_takes_no_follower(self):
        # Tests [@ANCHOR: UX_SUBSCRIBE]
        self.group.is_suspended_from_websites = True
        self.env.flush_all()
        self.authenticate(self.reader.login, self.reader.login)
        self.assertEqual(self._subscribe("sub-group").status_code, 404)
        self.assertNotIn(self.reader.partner_id, self._followers(self.group))

    def test_anonymous_caller_adds_nobody(self):
        # Tests [@ANCHOR: UX_SUBSCRIBE]
        self.authenticate(None, None)
        response = self.url_open(
            "/sub-owner/subscribe", data={"csrf_token": odoo.http.Request.csrf_token(self)}, method="POST", allow_redirects=False
        )
        self.assertIn(response.status_code, (302, 303, 401, 403, 404))
        self.assertNotEqual(response.json() if response.headers.get("Content-Type", "").startswith("application/json") else None, {"success": True})
        self.assertNotIn(self.reader.partner_id, self._followers(self.owner.partner_id))
        self.assertEqual(self._followers(self.owner.partner_id).filtered(lambda p: p != self.owner.partner_id), self.env["res.partner"])
