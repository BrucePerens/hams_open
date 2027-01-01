#!/usr/bin/env python3
# Copyright © Bruce Perens K6BP. AGPL-3.0.
"""Tests for firefox_smoke.py: a real headless Firefox against pages served from a temporary directory."""
import functools
import http.server
import os
import sys
import tempfile
import threading
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import firefox_smoke  # noqa: E402


class _Quiet(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *_args):
        pass


class PureTests(unittest.TestCase):
    # Tests [@ANCHOR: firefox_smoke:script_errors]
    def test_only_error_level_log_entries_count(self):
        events = [{"method": "log.entryAdded", "params": {"level": "warn", "text": "w"}},
                  {"method": "log.entryAdded", "params": {"level": "error", "text": "e"}},
                  {"method": "browsingContext.load", "params": {}}]
        events += [{"method": "log.entryAdded", "params": {"level": "error", "text": "CSP: (Report-Only policy) would block"}}]
        self.assertEqual(firefox_smoke.script_errors(events), ["e"])


@unittest.skipUnless(firefox_smoke.find_firefox(), "firefox-esr is not installed")
class FirefoxTests(unittest.TestCase):
    def setUp(self):
        site = tempfile.TemporaryDirectory()
        self.addCleanup(site.cleanup)
        for name, body in (("good.html", "ok"), ("bad.html", '<script>console.error("boom"); nosuch();</script>')):
            with open(os.path.join(site.name, name), "w", encoding="utf-8") as handle:
                handle.write("<html><body>%s</body></html>" % body)
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(_Quiet, directory=site.name))
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        self.base = "http://127.0.0.1:%d" % server.server_address[1]

    # Tests [@ANCHOR: firefox_smoke:check]
    def test_a_script_error_and_a_console_error_fail_and_a_clean_page_passes(self):
        firefox_smoke.check(self.base, ["/good.html"])
        with self.assertRaisesRegex(RuntimeError, "(?s)2 script errors.*boom.*nosuch"):
            firefox_smoke.check(self.base, ["/good.html", "/bad.html"])


if __name__ == "__main__":
    unittest.main()
