# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""The Odoo build age check. Plain unittest, no Odoo:
    python3 pager_duty/daemon/test_check_odoo_build_age.py
"""
# Tests [@ANCHOR: pager_duty:odoo_build_date]
# Tests [@ANCHOR: pager_duty:odoo_build_versions]
# Tests [@ANCHOR: pager_duty:odoo_build_problem]
# Tests [@ANCHOR: pager_duty:odoo_build_main]
import contextlib
import datetime
import io
import os
import subprocess
import sys
import unittest
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import check_odoo_build_age as check  # noqa: E402

POLICY = """odoo:
  Installed: 19.0.20261107
  Candidate: {candidate}
  Version table:
 *** 19.0.20261107 100
"""


def run_main(installed_candidate, today, argv=()):
    out, err = io.StringIO(), io.StringIO()
    with mock.patch.object(check, "package_versions", return_value=installed_candidate), \
            contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
        code = check.main(list(argv), today=today)
    return code, out.getvalue(), err.getvalue()


class BuildAgeTests(unittest.TestCase):
    def test_the_date_is_read_from_the_nightly_version(self):
        self.assertEqual(check.build_date("19.0.20261107"), datetime.date(2026, 11, 7))
        self.assertEqual(check.build_date("19.0.20261107-1"), datetime.date(2026, 11, 7))
        self.assertIsNone(check.build_date("19.0"))
        self.assertIsNone(check.build_date("19.0.20261399"))
        self.assertIsNone(check.build_date(None))

    def test_a_recent_current_build_is_healthy(self):
        code, out, err = run_main(("19.0.20261107", "19.0.20261107"), datetime.date(2026, 12, 4))
        self.assertEqual((code, err), (0, ""))
        self.assertIn("current", out)

    def test_an_old_build_is_low_and_the_limit_is_a_parameter(self):
        code, _, err = run_main(("19.0.20261107", "19.0.20261107"), datetime.date(2026, 12, 8))
        self.assertEqual(code, 1)
        self.assertTrue(err.startswith("SEVERITY:low\n"))
        self.assertIn("31 days old", err)
        self.assertEqual(run_main(("19.0.20261107", "19.0.20261107"), datetime.date(2026, 12, 8), ["--max-age-days", "60"])[0], 0)

    def test_a_newer_nightly_does_not_fire(self):
        code, out, err = run_main(("19.0.20261107", "19.0.20261203"), datetime.date(2026, 11, 10))
        self.assertEqual((code, err), (0, ""))
        self.assertIn("current", out)

    def test_an_unreadable_version_or_a_missing_package_pages(self):
        for pair in (("weird", None), (None, None)):
            code, _, err = run_main(pair, datetime.date(2026, 12, 4))
            self.assertEqual(code, 1)
            self.assertTrue(err.startswith("SEVERITY:high\n"), pair)

    def test_apt_cache_output_is_parsed_and_none_means_missing(self):
        done = subprocess.CompletedProcess([], 0, stdout=POLICY.format(candidate="19.0.20261203"))
        with mock.patch.object(check.subprocess, "run", return_value=done):
            self.assertEqual(check.package_versions("odoo"), ("19.0.20261107", "19.0.20261203"))
        done = subprocess.CompletedProcess([], 0, stdout="odoo:\n  Installed: (none)\n  Candidate: (none)\n")
        with mock.patch.object(check.subprocess, "run", return_value=done):
            self.assertEqual(check.package_versions("odoo"), (None, None))

    def test_apt_cache_runs_untranslated(self):
        done = subprocess.CompletedProcess([], 0, stdout=POLICY.format(candidate="19.0.20261203"))
        with mock.patch.object(check.subprocess, "run", return_value=done) as run, \
                mock.patch.dict(os.environ, {"LC_ALL": "de_DE.UTF-8", "LANGUAGE": "de"}):
            check.package_versions("odoo")
        env = run.call_args.kwargs["env"]
        self.assertEqual(env["LC_ALL"], "C")
        self.assertNotIn("LANGUAGE", env)

    def test_a_failing_apt_cache_pages(self):
        with mock.patch.object(check, "package_versions", side_effect=FileNotFoundError("apt-cache")), \
                contextlib.redirect_stderr(io.StringIO()) as err:
            self.assertEqual(check.main([]), 1)
        self.assertTrue(err.getvalue().startswith("SEVERITY:high\n"))


if __name__ == "__main__":
    unittest.main()
