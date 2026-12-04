# SPDX-License-Identifier: AGPL-3.0-or-later
from odoo.tests.common import tagged
from odoo.addons.zero_sudo.tests.common import HamsHttpCase


@tagged("post_install", "-at_install")
class TestInternalPageRoute(HamsHttpCase):
    """/manual/internal/page/<n> is administrators-only: everyone else is told 404, exactly as for /manual/internal."""

    def setUp(self):
        super().setUp()
        self.env["res.users"].create(
            {
                "name": "Internal Page Member",
                "login": "internal_page_member",
                "password": "internal_page_member",
                "email": "internal_page_member@example.com",
                "group_ids": [(6, 0, [self.env.ref("base.group_portal").id])],
            }
        )

    def test_anonymous_gets_404_on_every_page(self):
        # Tests [@ANCHOR: knowledge:internal_index]
        self.authenticate(None, None)
        for path in ("/manual/internal", "/manual/internal/page/1", "/manual/internal/page/2", "/manual/internal/page/1?search=a"):
            self.assertEqual(self.url_open(path).status_code, 404, path)

    def test_portal_member_gets_404_on_every_page(self):
        # Tests [@ANCHOR: knowledge:internal_index]
        self.authenticate("internal_page_member", "internal_page_member")
        for path in ("/manual/internal", "/manual/internal/page/1", "/manual/internal/page/2"):
            self.assertEqual(self.url_open(path).status_code, 404, path)

    def test_oversized_page_number_is_404_not_500(self):
        # Tests [@ANCHOR: knowledge:internal_index]
        self.authenticate(None, None)
        self.assertEqual(self.url_open("/manual/internal/page/99999999999999999999").status_code, 404)
