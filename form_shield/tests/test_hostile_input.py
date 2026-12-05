# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Hostile input to the form shield: the challenge endpoint's body, and a forged or junk solved response on a gated form.
Whatever arrives, the answer is a challenge or a refusal, never a 500, and a junk response is never accepted."""
from odoo.addons.zero_sudo.tests.common import HamsHttpCase, HamsTransactionCase
from odoo.tests import tagged

from .. import tokens

JUNK = (
    "", " ", "\x00", "a\x00b", "v1", "v1.pow", "." * 50, "." * 5000, "x" * 100000, "é" * 3000, "\ud800".encode("utf-8", "surrogatepass").decode("utf-8", "replace"),
    "v1.pow.9999999999999999999999.1.16.00112233aabbccdd.0123456789abcdef." + "0" * 40,
    "v1.pow.-1.-1.-1.zz.zz." + "0" * 40, "v1.q.1000.1600.0.00112233aabbccdd.0123456789abcdef." + "0" * 40 + "." + "9" * 5000,
    "{}", "[]", "null", "../../etc/passwd", "'; DROP TABLE x;--",
)


@tagged("post_install", "-at_install", "form_shield")
class TestHostileChallengeRequests(HamsHttpCase):
    # Tests [@ANCHOR: form_shield:challenge_route]

    def test_the_challenge_endpoint_answers_every_hostile_body_with_a_challenge_or_a_refusal(self):
        bodies = (b"", b"\x00", b"{", b"kind=%00", b"kind=" + b"q" * 100000, b"kind[]=q&kind[x]=1", b"\xff\xfe",
                  b"[" * 100000, b"kind=q&kind=pow", b"--x\r\n", b"kind=" + "é".encode() * 1000)
        for content_type in ("application/json", "text/plain", "application/x-www-form-urlencoded", "multipart/form-data; boundary=x",
                             "multipart/form-data", "application/xml", ""):
            for body in bodies:
                with self.subTest(content_type=content_type, body=body[:20]):
                    headers = {"Content-Type": content_type} if content_type else {}
                    response = self.url_open("/form_shield/challenge", data=body, headers=headers, method="POST", timeout=30)
                    self.assertIn(response.status_code, (200, 400, 429), response.text[:200])
                    if response.status_code == 200:
                        self.assertEqual(response.headers["Cache-Control"], "no-store")
                        self.assertIn(response.json()["kind"], ("pow", "q"))

    def test_other_methods_on_the_challenge_endpoint_are_refused(self):
        for method in ("GET", "PUT", "DELETE", "PATCH"):
            response = self.url_open("/form_shield/challenge", data=b"x" if method != "GET" else None, method=method)
            self.assertIn(response.status_code, (404, 405), method)


@tagged("post_install", "-at_install", "form_shield")
class TestHostileSolvedResponses(HamsTransactionCase):
    # Tests [@ANCHOR: form_shield:captcha_hook]

    def test_a_junk_response_on_a_gated_form_is_refused_and_never_raises(self):
        shield = self.env(user=self.env.ref("base.public_user"))["form.shield"]
        for action in ("website_form", "website_event_registration", "website_mail_follow", "x" * 5000):
            for response in JUNK:
                with self.subTest(action=action[:12], response=response[:20]):
                    verdict = shield.check(action, response, own_cursor=True)
                    self.assertFalse(verdict.ok)

    def test_the_token_parsers_refuse_junk_without_raising(self):
        for junk in JUNK:
            with self.subTest(junk=junk[:20]):
                parsed, reason = tokens.parse_challenge("key", junk)
                self.assertIsNone(parsed)
                self.assertTrue(reason)
