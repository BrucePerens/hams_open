# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Who can read the public compliance and legal pages (anonymous, portal member, internal staff, admin), and what a
state-changing request without a CSRF token gets: a 4xx, never a 500 and never a page."""
from odoo.addons.zero_sudo.tests.common import HamsHttpCase
from odoo.tests.common import tagged

PUBLIC_PAGES = ("/compliance", "/compliance/dmca", "/privacy", "/cookie-policy", "/terms", "/accessibility")


@tagged("post_install", "-at_install")
class TestComplianceControllerAccess(HamsHttpCase):
    def _user(self, login, group_xmlid):
        user = self.env["res.users"].create({
            "name": login, "login": login, "email": f"{login}@example.com",
            "group_ids": [(6, 0, [self.env.ref(group_xmlid).id])],
        })
        user.password = login
        return user

    def test_every_caller_kind_reads_the_public_pages(self):
        # Tests [@ANCHOR: COMM_compliance_index_route]
        # Tests [@ANCHOR: compliance:dmca_page_route]
        self._user("cmp_portal", "base.group_portal")
        self._user("cmp_staff", "base.group_user")
        for who in (None, "cmp_portal", "cmp_staff", "admin"):
            if who is None:
                self.authenticate(None, None)
            else:
                self.authenticate(who, "admin" if who == "admin" else who)
            for path in PUBLIC_PAGES:
                with self.subTest(who=who, path=path):
                    response = self.url_open(path, allow_redirects=False)
                    self.assertEqual(response.status_code, 200)

    def test_the_directory_links_the_legal_pages_for_anyone(self):
        # Tests [@ANCHOR: COMM_compliance_index_route]
        self.authenticate(None, None)
        text = self.url_open("/compliance").text
        for path in ("/privacy", "/terms", "/cookie-policy", "/accessibility"):
            self.assertIn(path, text)

    def test_a_post_without_a_csrf_token_is_refused_not_served(self):
        # Tests [@ANCHOR: COMM_compliance_index_route]
        # Tests [@ANCHOR: compliance:dmca_page_route]
        self.authenticate(None, None)
        for path in ("/compliance", "/compliance/dmca"):
            with self.subTest(path=path):
                response = self.url_open(path, data={"x": "1"}, allow_redirects=False)
                self.assertIn(response.status_code, (400, 403, 404, 405))

    def test_an_unknown_compliance_path_is_a_404(self):
        self.authenticate(None, None)
        self.assertEqual(self.url_open("/compliance/no-such-page-xyz", allow_redirects=False).status_code, 404)
