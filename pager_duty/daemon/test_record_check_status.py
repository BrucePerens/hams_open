# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Tests [@ANCHOR: pager_duty:record_check_status]: the monitor reports a check's result through pager.check.report_status and
falls back to the old generic write only when the server answers HTTP 404 (not upgraded yet). Plain unittest, no Odoo:
    python3 pager_duty/daemon/test_record_check_status.py
"""
import os
import sys
import unittest
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import generalized_monitor as gm  # noqa: E402


class RecordCheckStatusTests(unittest.TestCase):
    def test_a_result_goes_through_report_status(self):
        client = mock.MagicMock()
        gm.record_check_status(client, {"id": 5}, False)
        client.execute.assert_called_once_with("pager.check", "report_status", ids=[5], passing=False)

    def test_only_a_404_falls_back_to_write(self):
        client = mock.MagicMock()
        client.execute.side_effect = [RuntimeError("JSON-2 API Error 404: not found"), True]
        gm.record_check_status(client, {"id": 5}, True)
        self.assertEqual(client.execute.call_count, 2)
        method = client.execute.call_args_list[1]
        self.assertEqual(method.args, ("pager.check", "write"))
        self.assertEqual(method.kwargs["vals"]["status"], "passing")

    def test_a_refusal_is_not_retried_as_write(self):
        client = mock.MagicMock()
        client.execute.side_effect = RuntimeError("JSON-2 API Error 403: refused")
        gm.record_check_status(client, {"id": 5}, True)  # logged, never raised
        self.assertEqual(client.execute.call_count, 1)

    def test_an_error_that_only_quotes_a_404_is_not_retried_as_write(self):
        client = mock.MagicMock()
        client.execute.side_effect = RuntimeError("JSON-2 API Error 500: upstream said JSON-2 API Error 404")
        gm.record_check_status(client, {"id": 5}, True)
        self.assertEqual(client.execute.call_count, 1)

if __name__ == "__main__":
    unittest.main()
