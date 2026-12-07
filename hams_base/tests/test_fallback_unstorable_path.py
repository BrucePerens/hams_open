# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""A request path no stored page or attachment can have gets a clean answer: a NUL is refused with a 400 while the URL is matched
(zero_sudo:nul_byte_in_path, in every module set), a backslash that ends the path is a 404."""
from odoo.addons.zero_sudo.tests.common import HamsHttpCase
from odoo.tests import tagged

PATHS = ("/nosuchpage/%00", "/%00", "/a%00b/c", "/nosuchpage%00", "/%5c", "/nosuchpage%5c", "/a/%5c", "/my/site/ownerone/page/%00", "/community/page/%00")


@tagged("post_install", "-at_install", "hams_base")
class TestFallbackRefusesUnstorablePaths(HamsHttpCase):
    # Tests [@ANCHOR: hams_base:fallback_unstorable_path]

    def test_a_path_with_a_nul_is_a_400_and_a_trailing_backslash_a_404_and_logs_no_error(self):
        for login in (None, "admin"):
            if login:
                self.authenticate(login, login)
            for path in PATHS:
                with self.subTest(login=login, path=path):
                    with self.assertNoLogs("odoo.sql_db", "ERROR"), self.assertNoLogs("odoo.http", "ERROR"):
                        response = self.url_open(path, allow_redirects=False)
                    self.assertEqual(response.status_code, 400 if "%00" in path else 404)

    def test_an_ordinary_missing_page_is_still_a_404(self):
        self.assertEqual(self.url_open("/nosuchpage-fuzz", allow_redirects=False).status_code, 404)
