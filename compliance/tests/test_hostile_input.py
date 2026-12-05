# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Hostile requests to the public compliance pages: junk paths, queries, bodies and methods never answer a 500."""
from odoo.addons.zero_sudo.tests.common import HamsHttpCase
from odoo.tests.common import tagged


@tagged("post_install", "-at_install")
class TestHostileCompliancePages(HamsHttpCase):
    # Tests [@ANCHOR: COMM_compliance_index_route]
    # Tests [@ANCHOR: compliance:dmca_page_route]
    # Tests [@ANCHOR: zero_sudo:nul_byte_in_path]

    def test_compliance_pages_take_any_query_and_method_without_a_500(self):
        for path in ("/compliance", "/compliance/dmca", "/compliance/" + "9" * 4000, "/compliance/%00", "/compliance/dmca/%00"):
            for query in ("", "?x=%00", "?" + "a=1&" * 5000, "?lang=%00", "?search=" + "x" * 50000):
                for method in ("GET", "POST", "HEAD", "PUT", "OPTIONS"):
                    with self.subTest(path=path[:30], query=query[:12], method=method):
                        response = self.url_open(path + query, data=b"\x00" if method in ("POST", "PUT") else None, method=method,
                                                 allow_redirects=False, timeout=60)
                        self.assertLess(response.status_code, 500)
