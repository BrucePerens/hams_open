# -*- coding: utf-8 -*-
# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Tests added to kill the mutants a mutation audit (2026-12-23) left alive in the secret canary's detector and WSGI scan: the
16-character boundary of a path piece, which responses are scannable, what the WSGI wrapper passes through untouched, how
undecodable bytes are scanned, and that every field of a mail alarm is escaped."""
import hashlib
from types import SimpleNamespace

from odoo.tests import tagged
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase

from odoo.addons.hams_secret_canary import alerts, detector, wsgi_scan

from .test_canary_units import SALT, _Env


def _run(application, scan=None):
    scans = []
    wrapped = wsgi_scan.scan_wsgi(application, scan or (lambda text, path: scans.append((text, path))))
    return wrapped, scans


@tagged("post_install", "-at_install")
class TestDetectorBoundaries(HamsTransactionCase):
    # Tests [@ANCHOR: hams_secret_canary:candidates]
    def test_a_sixteen_character_piece_between_slashes_is_found_and_a_fifteen_is_not(self):
        for length, found in ((16, True), (15, False)):
            secret = "S" * length
            table = {hashlib.sha256((SALT + secret).encode()).hexdigest(): ("piece", "secret")}
            matches = detector.find_matches("aaaaaaaa/" + secret, SALT, table)
            self.assertEqual(matches, [("piece", "secret")] if found else [], length)

    def test_the_scan_limit_is_one_mebibyte(self):
        self.assertEqual(detector.MAX_SCAN_BYTES, 1048576)

    # Tests [@ANCHOR: hams_secret_canary:scannable_response]
    def test_a_passthrough_response_is_not_scannable_even_when_it_is_a_sequence(self):
        text = dict(mimetype="text/html")
        self.assertTrue(detector.scannable_response(SimpleNamespace(direct_passthrough=False, is_sequence=True, **text)))
        self.assertFalse(detector.scannable_response(SimpleNamespace(direct_passthrough=True, is_sequence=True, **text)))
        self.assertFalse(detector.scannable_response(SimpleNamespace(direct_passthrough=False, is_sequence=False, **text)))


@tagged("post_install", "-at_install")
class TestWsgiScanPassThrough(HamsTransactionCase):
    # Tests [@ANCHOR: hams_secret_canary:scan_wsgi]
    def _call(self, application, scan=None):
        wrapped, scans = _run(application, scan)
        started = []
        body = wrapped({"PATH_INFO": "/p"}, lambda *args: started.append(args))
        return body, scans, started

    def test_a_response_without_a_content_type_is_returned_as_it_is_and_never_scanned(self):
        body = [b"hello"]

        def app(environ, start_response):
            start_response("200 OK", [("X-Other", "1")])
            return body

        result, scans, _started = self._call(app)
        self.assertIs(result, body)
        self.assertEqual(scans, [])

    def test_a_response_that_is_not_text_is_returned_as_it_is_and_never_scanned(self):
        body = [b"\x89PNG"]

        def app(environ, start_response):
            start_response("200 OK", [("Content-Type", "image/png")])
            return body

        result, scans, _started = self._call(app)
        self.assertIs(result, body)
        self.assertEqual(scans, [])

    def test_the_error_information_reaches_the_server_s_start_response(self):
        info = (ValueError, ValueError("x"), None)

        def app(environ, start_response):
            start_response("500 Error", [("Content-Type", "text/plain")], info)
            return [b"x"]

        _result, _scans, started = self._call(app)
        self.assertEqual(started, [("500 Error", [("Content-Type", "text/plain")], info)])

        def plain(environ, start_response):
            start_response("200 OK", [("Content-Type", "text/plain")])
            return [b"x"]

        _result, _scans, started = self._call(plain)
        self.assertEqual(started, [("200 OK", [("Content-Type", "text/plain")])])

    def test_undecodable_bytes_are_scanned_as_replacement_characters_and_only_the_limit_is_read(self):
        def app(environ, start_response):
            start_response("200 OK", [("Content-Type", "text/plain; charset=utf-8")])
            return [b"a\xffb", b"c" * (detector.MAX_SCAN_BYTES - 2), b"TAIL"]

        result, scans, _started = self._call(app)
        self.assertEqual(b"".join(result), b"a\xffb" + b"c" * (detector.MAX_SCAN_BYTES - 2) + b"TAIL")
        self.assertEqual(len(scans), 1)
        text, path = scans[0]
        self.assertEqual(path, "/p")
        self.assertTrue(text.startswith("a\ufffdb"))
        self.assertNotIn("\ufffdb\ufffd", text)
        self.assertEqual(len(text.encode("utf-8")), detector.MAX_SCAN_BYTES + 2)
        self.assertNotIn("TAIL", text)


@tagged("post_install", "-at_install")
class TestMailAlarmEscapesEveryField(HamsTransactionCase):
    # Tests [@ANCHOR: hams_secret_canary:mail_backend]
    def test_kind_label_source_and_place_are_each_escaped(self):
        env = _Env()
        alerts.mail_backend(env, alerts.Alarm("<b>label</b>", "<i>kind</i>", "<u>source</u>", "<s>where</s>"))
        body = env.service.created[0][1]["body_html"]
        for tag in "bius":
            self.assertNotIn("<%s>" % tag, body)
        for word in ("label", "kind", "source", "where"):
            self.assertIn("&lt;", body)
            self.assertIn(word + "&lt;", body)
