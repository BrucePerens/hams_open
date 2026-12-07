# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Hostile requests to the public manual routes (and the compliance pages, which share the website layer): slugs and ids
that are huge, NUL, dot-segments or not numbers, searches that are huge or full of LIKE wildcards, wrong methods and a
vote with junk fields. A 500 is a server-exception ticket per probe; none may answer one, and a hidden article must
never appear in an answer."""
import odoo.http
from odoo.addons.zero_sudo.tests.common import HamsHttpCase
from odoo.tests.common import tagged

HOSTILE_SEGMENTS = ("9" * 4000, "0" * 4000, "-1", "%00", "a%00b", "..%2f..%2fetc%2fpasswd", "%E2%80%AE", "%FF", "1-" + "x" * 5000,
                    "2147483648-x", "9" * 40, "1e999", "%25", "%5c", "_", "%2e%2e", "x" * 10000)


@tagged("post_install", "-at_install")
class TestHostileManualRoutes(HamsHttpCase):
    # Tests [@ANCHOR: controller_manual_article_view]
    # Tests [@ANCHOR: controller_manual_search]

    def setUp(self):
        super().setUp()
        self.hidden = self.env["knowledge.article"].create(
            {"name": "Hostile hidden article", "body": "<p>hostile-hidden-marker</p>", "is_published": False}
        )

    def _no_5xx(self, path, **kwargs):
        response = self.url_open(path, allow_redirects=False, timeout=60, **kwargs)
        self.assertLess(response.status_code, 500, f"{path[:80]} answered {response.status_code}")
        self.assertNotIn("hostile-hidden-marker", response.text, path[:80])
        return response

    def test_hostile_article_slugs_and_names_are_never_a_500(self):
        for segment in HOSTILE_SEGMENTS:
            for route in ("/manual/", "/manual/by_name/", "/manual/internal/page/", "/manual/feedback/"):
                with self.subTest(route=route, segment=segment[:20]):
                    self._no_5xx(route + segment)
        self._no_5xx(f"/manual/{self.hidden.id}")
        self._no_5xx(f"/manual/{self.hidden.id}-hostile-hidden-article")

    def test_hostile_searches_are_never_a_500_and_match_nothing_hidden(self):
        for term in ("%00", "a%00b", "x" * 50000, "%25", "%25%25%25", "_", "%5c", "%27%20OR%201=1--", "%E2%80%AE", "%FF"):
            with self.subTest(term=term[:20]):
                self._no_5xx("/manual/search?search=" + term)
        self._no_5xx("/manual/search?search=a&search=b&search[]=c&search[x]=1")

    def test_wrong_methods_and_bodies_on_manual_routes_are_never_a_500(self):
        for path in ("/manual", "/manual/search", "/manual/by_name/x", "/knowledge/home", "/manual/internal", "/manual/feedback"):
            for method in ("POST", "PUT", "DELETE", "PATCH", "OPTIONS"):
                with self.subTest(path=path, method=method):
                    self._no_5xx(path, data=b"\x00" * 1000, method=method, headers={"Content-Type": "application/json"})

    def test_a_vote_with_junk_fields_records_nothing(self):
        # Tests [@ANCHOR: controller_manual_feedback]
        self.authenticate(None, None)
        token = odoo.http.Request.csrf_token(self)
        for data in ({"article_id": "\x00", "is_helpful": "\x00"}, {"article_id": [1, 2], "is_helpful": {"a": 1}},
                     {"article_id": str(self.hidden.id), "is_helpful": "1"}, {"article_id": "1" * 300, "is_helpful": "1" * 300},
                     {"article_id": str(self.hidden.id), "is_helpful": "1", "website_feedback_honeypot": "x"}):
            with self.subTest(data=repr(data)[:40]):
                response = self.url_open("/manual/feedback", data={"csrf_token": token, **data}, method="POST", allow_redirects=False)
                self.assertLess(response.status_code, 500)
        self.hidden.invalidate_recordset(["helpful_count", "unhelpful_count"])
        self.assertEqual((self.hidden.helpful_count, self.hidden.unhelpful_count), (0, 0))
