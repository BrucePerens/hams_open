# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""A log line that is not valid UTF-8 must not kill a log check's tail thread. Plain unittest, no Odoo:
    python3 pager_duty/daemon/test_log_tail_encoding.py
"""
import io
import os
import re
import sys
import tempfile
import threading
import time
import unittest
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import generalized_monitor as gm  # noqa: E402


class LogTailEncoding(unittest.TestCase):
    def test_a_non_utf8_line_does_not_kill_the_tail_thread(self):
        # Tests [@ANCHOR: pager_duty:log_tail_thread]
        handle, path = tempfile.mkstemp(suffix=".log")
        os.close(handle)
        self.addCleanup(os.remove, path)
        check = {"name": "Encoding test log", "target": path, "regex": "boom", "grace": 0}
        with mock.patch.object(gm, "report") as report, \
                mock.patch.object(gm.pagerduty_maintenance, "read_flag", return_value={"state": "off"}):
            thread = threading.Thread(target=gm.log_tail_thread, args=("client", check), daemon=True)
            thread.start()
            # The tailer starts at the end of the file, whenever the thread gets to run: keep appending the pair of lines
            # until it has seen one. The deadline is only a safety net.
            deadline = time.time() + 120
            while not report.called and time.time() < deadline:
                with open(path, "ab") as log:
                    log.write(b"garbage \xff\xfe bytes\nboom happened\n")
                time.sleep(0.05)
            self.assertTrue(report.called, "the tail thread died on the non-UTF-8 line and never saw the next one")
            self.assertTrue(thread.is_alive())

    def test_a_file_truncated_in_place_is_read_again_from_the_start(self):
        # Tests [@ANCHOR: pager_duty:log_tail_thread]
        handle, path = tempfile.mkstemp(suffix=".log")
        os.close(handle)
        self.addCleanup(os.remove, path)
        check = {"name": "Truncate test log", "target": path, "regex": "boom", "grace": 0}
        with mock.patch.object(gm, "report") as report, \
                mock.patch.object(gm.pagerduty_maintenance, "read_flag", return_value={"state": "off"}):
            thread = threading.Thread(target=gm.log_tail_thread, args=("client", check), daemon=True)
            thread.start()
            deadline = time.time() + 120
            # First get past the start-at-end seek: keep appending until the tailer has read a line.
            while not report.called and time.time() < deadline:
                with open(path, "a") as log:
                    log.write("boom one\n")
                time.sleep(0.05)
            self.assertTrue(report.called, "the tailer never read the file")
            # Truncate in place (same inode) and write a shorter, distinct line than the tailer's read position.
            report.reset_mock()
            while not report.called and time.time() < deadline:
                with open(path, "w") as log:
                    log.write("boom\n")
                time.sleep(0.05)
            self.assertTrue(report.called, "alerts stopped after the log was truncated in place")

    def _tail(self, regex):
        handle, path = tempfile.mkstemp(suffix=".log")
        os.close(handle)
        self.addCleanup(os.remove, path)
        check = {"name": "Long line test log", "target": path, "regex": regex, "grace": 0}
        patches = (mock.patch.object(gm, "report"),
                   mock.patch.object(gm.pagerduty_maintenance, "read_flag", return_value={"state": "off"}))
        report = patches[0].start()
        patches[1].start()
        self.addCleanup(patches[0].stop)
        self.addCleanup(patches[1].stop)
        threading.Thread(target=gm.log_tail_thread, args=("client", check), daemon=True).start()
        # Small lines are written whole: keep writing until the tailer, which starts at the end of the file, has read one.
        deadline = time.time() + 120
        while not report.called and time.time() < deadline:
            with open(path, "a") as log:
                log.write("sentinel\n")
            time.sleep(0.05)
        self.assertTrue(report.called, "the tailer never read the file")
        time.sleep(0.3)
        report.reset_mock()
        return path, report

    def _write_and_wait(self, path, report, line):
        with open(path, "a") as log:
            log.write(line + "\n")
        deadline = time.time() + 30
        while not report.called and time.time() < deadline:
            time.sleep(0.05)
        time.sleep(1)  # any further alert for the same line would come now

    # [@ANCHOR: pager_duty:test_log_tail_long_line]
    def test_one_long_line_is_one_alert_with_a_bounded_message(self):
        # Tests [@ANCHOR: pager_duty:log_tail_thread]
        # Tests [@ANCHOR: pager_duty:read_log_line]
        path, report = self._tail("boom|sentinel")
        self._write_and_wait(path, report, "boom " * (gm.MAX_LOG_LINE_CHARS // 2))  # a match in every 64K piece
        self.assertEqual(report.call_count, 1)
        self.assertLessEqual(len(report.call_args.args[2]), gm.MAX_LOG_LINE_CHARS)

    def test_a_pattern_across_a_piece_boundary_is_found(self):
        # Tests [@ANCHOR: pager_duty:log_tail_thread]
        # Tests [@ANCHOR: pager_duty:read_log_line]
        path, report = self._tail("needle|sentinel")
        self._write_and_wait(path, report, "x" * (gm.MAX_LOG_LINE_CHARS - 3) + "needle" + "y" * 100)
        self.assertEqual(report.call_count, 1)

    def test_an_anchored_pattern_does_not_match_at_a_piece_seam(self):
        # Tests [@ANCHOR: pager_duty:read_log_line]
        line = "a" * gm.MAX_LOG_LINE_CHARS + "bbb\n"
        # The last LOG_LINE_OVERLAP_CHARS of the first piece plus the next piece start with 4096 "a": not a line start.
        seam = re.compile("^a{%d}b" % gm.LOG_LINE_OVERLAP_CHARS)
        self.assertFalse(gm.read_log_line(io.StringIO(line), seam)[1])
        self.assertTrue(gm.read_log_line(io.StringIO(line), re.compile("^a{10}"))[1])  # a real line start still matches
        self.assertTrue(gm.read_log_line(io.StringIO(line), re.compile("a{%d}b" % gm.LOG_LINE_OVERLAP_CHARS))[1])  # unanchored seam match still found

    def test_a_half_written_last_line_is_held_until_its_newline(self):
        # Tests [@ANCHOR: pager_duty:read_log_line]
        handle, path = tempfile.mkstemp(suffix=".log")
        os.close(handle)
        self.addCleanup(os.remove, path)
        pattern = re.compile("boom now")
        with open(path, "w") as log:
            log.write("boom ")
        with open(path, "r") as f:
            self.assertEqual(gm.read_log_line(f, pattern), ("", False))
            with open(path, "a") as log:
                log.write("now\n")
            self.assertEqual(gm.read_log_line(f, pattern), ("boom now\n", True))
            self.assertEqual(gm.read_log_line(f, pattern), ("", False))


if __name__ == "__main__":
    unittest.main()
