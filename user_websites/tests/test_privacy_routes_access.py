# -*- coding: utf-8 -*-
# Copyright © Bruce Perens K6BP. Licensed under the GNU Affero General Public License v3.0 or later (AGPL-3.0-or-later).
"""Access rules of the /my/privacy routes: anonymous callers go to the login form, a member reaches their own pages,
POST-only routes refuse a GET, and a POST with no CSRF token is refused and changes nothing."""
import odoo
from odoo.addons.zero_sudo.tests.common import HamsHttpCase
from odoo.tests import tagged

AUTH_PATHS = ("/my/privacy", "/my/privacy/export", "/my/privacy/export.zip", "/my/privacy/delete_content")


@tagged("post_install", "-at_install")
class TestPrivacyRoutesAccess(HamsHttpCase):
    def setUp(self):
        super().setUp()
        self.member = self.env["res.users"].create({
            "name": "Access Member", "login": "priv_access", "email": "priv_access@example.com",
            "website_slug": "priv-access",
            "group_ids": [(6, 0, [self.env.ref("base.group_portal").id,
                                  self.env.ref("user_websites.group_user_websites_user").id])],
        })
        self.member.password = "priv_access"

    def test_anonymous_callers_are_sent_to_the_login_form(self):
        # Tests [@ANCHOR: user_websites:COMM_privacy_dashboard]
        # Tests [@ANCHOR: user_websites:COMM_privacy_export]
        # Tests [@ANCHOR: user_websites:COMM_privacy_delete_content]
        self.authenticate(None, None)
        for path in AUTH_PATHS:
            for data in (None, {"csrf_token": "x"}):
                with self.subTest(path=path, post=bool(data)):
                    response = self.url_open(path, data=data, allow_redirects=False)
                    self.assertIn(response.status_code, (303, 302, 400, 404, 405))
                    if response.status_code in (302, 303):
                        self.assertIn("/web/login", response.headers["Location"])
        self.member.invalidate_recordset(["active"])
        self.assertTrue(self.member.active)

    def test_a_member_reaches_the_dashboard(self):
        # Tests [@ANCHOR: user_websites:COMM_privacy_dashboard]
        self.authenticate("priv_access", "priv_access")
        self.assertEqual(self.url_open("/my/privacy", allow_redirects=False).status_code, 200)

    def test_post_only_routes_refuse_a_get(self):
        # Tests [@ANCHOR: user_websites:COMM_privacy_delete_content]
        self.authenticate("priv_access", "priv_access")
        for path in ("/my/privacy/export.zip", "/my/privacy/delete_content"):
            with self.subTest(path=path):
                response = self.url_open(path, allow_redirects=False)
                self.assertIn(response.status_code, (400, 404, 405))
        self.member.invalidate_recordset(["active"])
        self.assertTrue(self.member.active)

    def test_a_post_without_a_csrf_token_changes_nothing(self):
        # Tests [@ANCHOR: user_websites:COMM_privacy_delete_content]
        self.authenticate("priv_access", "priv_access")
        for path in ("/my/privacy/delete_content", "/my/privacy/export.zip", "/my/privacy/export"):
            for data in ({}, {"csrf_token": ""}, {"csrf_token": "forged"}):
                with self.subTest(path=path, data=data):
                    response = self.url_open(path, data=data or {"x": "1"}, allow_redirects=False)
                    self.assertEqual(response.status_code, 400)
        self.member.invalidate_recordset(["active"])
        self.assertTrue(self.member.active)

    def test_unknown_form_fields_do_not_break_the_erasure(self):
        # Tests [@ANCHOR: user_websites:COMM_privacy_delete_content]
        self.authenticate("priv_access", "priv_access")
        response = self.url_open(
            "/my/privacy/delete_content",
            data={"csrf_token": odoo.http.Request.csrf_token(self), "nonsense": "<b>x</b>", "keep_x": "y" * 5000},
            method="POST", allow_redirects=False,
        )
        self.assertIn(response.status_code, (302, 303))
        self.assertTrue(response.headers["Location"].endswith(("/privacy/erased", "/privacy/erasing")))

    def test_a_nul_byte_in_the_form_is_a_400_and_erases_nothing(self):
        # Tests [@ANCHOR: user_websites:COMM_privacy_delete_content]
        self.authenticate("priv_access", "priv_access")
        response = self.url_open(
            "/my/privacy/delete_content",
            data={"csrf_token": odoo.http.Request.csrf_token(self), "nonsense": "a\x00b"},
            method="POST", allow_redirects=False,
        )
        self.assertEqual(response.status_code, 400)
        self.member.invalidate_recordset(["active"])
        self.assertTrue(self.member.active)
