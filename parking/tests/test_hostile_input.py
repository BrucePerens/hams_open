# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Hostile requests to a parking host: the for-sale inquiry POST with junk fields, a forged or huge body and junk Host headers, and junk
paths on every kind of parked domain. Never a 5xx, a traceback or a cookie, and no junk inquiry is stored."""
from odoo.addons.zero_sudo.tests.common import HamsHttpCase
from odoo.tests import tagged

from .. import utils

VIA_CLOUDFLARE = {"CF-Ray": "test-SJC"}
JUNK = ("", "\x00", "a\x00b", "x" * 100000, "9" * 400, "{}", "[]", "\u202e", "é" * 5000, "<script>alert(1)</script>", "a@b" + "c" * 5000)


@tagged("post_install", "-at_install", "parking")
class TestHostileParkingRoutes(HamsHttpCase):
    # Tests [@ANCHOR: parking:COMM_inquiry_controller]

    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        cls.env["tenant.site.own.host"].create([{"name": "main.parking-test.example"}, {"name": "*.main.parking-test.example"}])
        Domain = cls.env["parking.domain"]
        Domain.create({"name": "parked.example", "message": "Registered."})
        Domain.create({"name": "sale.example", "behavior": "for_sale", "price_text": "Offers over $5"})
        Domain.create({"name": "redir.example", "behavior": "redirect", "redirect_url": "https://target.example/base", "preserve_path": True})
        Domain.create({"name": "gone.example", "behavior": "gone"})

    def _check(self, response, label):
        self.assertLess(response.status_code, 500, f"{label} answered {response.status_code}")
        self.assertNotIn("Traceback", response.text, label)
        self.assertNotIn("Set-Cookie", response.headers, label)

    def test_the_inquiry_post_survives_junk_fields_and_hosts(self):
        count = self.env["parking.inquiry"].search_count([])
        for name in ("sale.example", "parked.example", "nobody.example", "SALE.example", "sale.example.", "\x7f"):
            for value in JUNK:
                data = {"token": value, "name": value, "email": value, "message": value, "website": value}
                for extra in ({}, {"X-Forwarded-For": value[:200].replace("\x00", ""), "X-Forwarded-Host": "sale.example"}):
                    with self.subTest(host=name[:20], value=value[:10]):
                        try:
                            response = self.url_open(utils.INQUIRY_PATH, data=data, headers=dict({"Host": name}, **VIA_CLOUDFLARE, **extra), allow_redirects=False, timeout=60)
                        except ValueError:
                            continue  # the HTTP client itself refuses a NUL or over-long header; nothing reached the server
                        self._check(response, f"POST inquiry host={name[:20]}")
        self.assertEqual(self.env["parking.inquiry"].search_count([]), count)

    def test_raw_bodies_and_wrong_types_on_the_inquiry_path(self):
        for content_type in ("application/json", "text/plain", "multipart/form-data; boundary=x", "multipart/form-data", "application/x-www-form-urlencoded", "application/xml"):
            for body in (b"", b"\x00" * 5000, b"{", b"[" * 50000, b"--x\r\n\r\n", b"\xff\xfe", b"token=" + b"x" * 200000, b"token[]=1&token[a]=2&email[]=x"):
                with self.subTest(content_type=content_type, body=body[:12]):
                    response = self.url_open(utils.INQUIRY_PATH, data=body, headers=dict({"Host": "sale.example", "Content-Type": content_type}, **VIA_CLOUDFLARE),
                                             allow_redirects=False, timeout=60)
                    self._check(response, f"POST {content_type} body {body[:12]!r}")
        self.assertFalse(self.env["parking.inquiry"].search_count([]))

    def test_junk_paths_and_methods_on_every_kind_of_parked_domain(self):
        paths = ("/", "//", "/%00", "/a%00b", "/" + "9" * 5000, "/..%2f..%2fetc%2fpasswd", "/%FF", "/%E2%80%AE", "/?a=" + "x" * 50000, "/?%00=1", "//evil.example/x?a=1",
                 "/\\evil.example", "/%2e%2e/%2e%2e", utils.INQUIRY_PATH, utils.INQUIRY_PATH + "/%00")
        for name in ("parked.example", "sale.example", "redir.example", "gone.example", "nobody.example"):
            for path in paths:
                for method in ("GET", "HEAD", "POST", "PUT", "DELETE", "OPTIONS", "PATCH"):
                    with self.subTest(host=name, path=path[:30], method=method):
                        response = self.url_open(path, data=None if method in ("GET", "HEAD") else b"x=1", method=method, headers=dict({"Host": name}, **VIA_CLOUDFLARE),
                                                 allow_redirects=False, timeout=60)
                        self._check(response, f"{method} {path[:30]} host={name}")
