# SPDX-License-Identifier: AGPL-3.0-or-later
from odoo.tests.common import tagged
from odoo.addons.zero_sudo.tests.common import HamsHttpCase


@tagged("post_install", "-at_install")
class TestSecurityTxtRoute(HamsHttpCase):
    """/.well-known/security.txt: canonical line, GET only, HEAD does not break it."""

    def test_canonical_points_back_at_this_file(self):
        # Tests [@ANCHOR: COMM_security_txt_route]
        text = self.url_open("/.well-known/security.txt").text
        canonical = [line for line in text.splitlines() if line.startswith("Canonical: ")]
        self.assertEqual(len(canonical), 1)
        self.assertTrue(canonical[0].endswith("/.well-known/security.txt"), canonical[0])
        self.assertTrue(canonical[0].startswith("Canonical: http"), canonical[0])

    def test_post_is_refused(self):
        # Tests [@ANCHOR: COMM_security_txt_route]
        response = self.url_open("/.well-known/security.txt", data={"a": "b"}, method="POST")
        self.assertIn(response.status_code, (400, 403, 404, 405))
