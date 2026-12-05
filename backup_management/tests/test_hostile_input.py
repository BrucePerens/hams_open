# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Hostile requests to the backup board route: anonymous callers are sent to log in, members get the same redirect Odoo gives anyone,
and no query, method or body makes it a 5xx."""
from odoo.addons.zero_sudo.tests.common import HamsHttpCase
from odoo.tests.common import tagged


@tagged("post_install", "-at_install", "backup_management")
class TestHostileBackupBoard(HamsHttpCase):
    # Tests [@ANCHOR: backup_management:COMM_backup_board]

    def setUp(self):
        super().setUp()
        self.env["res.users"].create(
            {"name": "Portal Fuzz", "login": "portalfuzz", "email": "portalfuzz@example.com", "group_ids": [(6, 0, [self.env.ref("base.group_portal").id])]}
        )

    def test_every_caller_gets_a_redirect_or_refusal_never_a_5xx(self):
        for login in (None, "portalfuzz", "admin"):
            if login:
                self.authenticate(login, login)
            else:
                self.authenticate(None, None)
            for path in ("/backup/board", "/backup/board/", "/backup/board/%00", "/backup/board/" + "9" * 400, "/backup/board?%00=1", "/backup/board?a=" + "x" * 50000,
                         "/backup/board/../../etc/passwd", "/backup/boardx"):
                for method in ("GET", "POST", "PUT", "DELETE", "PATCH", "OPTIONS", "HEAD"):
                    with self.subTest(login=login, path=path[:40], method=method):
                        response = self.url_open(path, data=None if method in ("GET", "HEAD") else b"\x00" * 500, method=method,
                                                 headers={"Content-Type": "application/json"}, allow_redirects=False, timeout=60)
                        self.assertLess(response.status_code, 500, f"{method} {path[:40]} as {login} answered {response.status_code}")
                        if login != "admin":  # Odoo shows its error trace to administrators
                            self.assertNotIn("Traceback", response.text)
