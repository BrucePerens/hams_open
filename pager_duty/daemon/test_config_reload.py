# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""The running daemon picks up a rewritten configuration file. Plain unittest, no Odoo:
    python3 pager_duty/daemon/test_config_reload.py
"""
import json
import os
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import generalized_monitor  # noqa: E402


def _write(path, checks, mtime):
    with open(path, "w", encoding="utf-8") as handle:
        json.dump({"checks": checks}, handle)
    os.utime(path, (mtime, mtime))


class ConfigReload(unittest.TestCase):
    def test_reload_checks_starts_new_stops_removed_and_keeps_unchanged(self):
        # Tests [@ANCHOR: pager_duty:reload_checks]
        # Tests [@ANCHOR: pager_duty:check_identity]
        # Tests [@ANCHOR: pager_duty:test_reload_checks_starts_new_stops_removed_and_keeps_unchanged]
        a = {"name": "A", "website_id": 1, "interval": 60}
        b = {"name": "B", "website_id": 1, "interval": 60}
        c = {"name": "C", "website_id": 2, "interval": 60}
        started, stopped = [], []
        with tempfile.TemporaryDirectory() as directory:
            path = os.path.join(directory, "pager_config.json")
            _write(path, [a, b], 1000)
            running = {generalized_monitor.check_identity(x): dict(x) for x in (a, b)}
            kept = running[("A", 1)]
            # Same mtime: nothing is read, nothing changes.
            self.assertEqual(generalized_monitor.reload_checks(path, running, 1000, started.append, stopped.append), 1000)
            self.assertEqual((started, stopped), ([], []))
            # New file: B is gone, C is new, A is unchanged (same object kept, so its thread and counters live on).
            a_new = dict(a, target="http://example.invalid/")
            _write(path, [a_new, c], 2000)
            self.assertEqual(generalized_monitor.reload_checks(path, running, 1000, started.append, stopped.append), 2000)
            self.assertEqual([x["name"] for x in started], ["C"])
            self.assertEqual([x["name"] for x in stopped], ["B"])
            self.assertIs(running[("A", 1)], kept)
            self.assertEqual(kept.get("target"), "http://example.invalid/")
            self.assertEqual(sorted(running), [("A", 1), ("C", 2)])

    def test_reload_checks_keeps_the_old_list_when_the_file_does_not_parse(self):
        # Tests [@ANCHOR: pager_duty:reload_checks]
        # Tests [@ANCHOR: pager_duty:test_reload_checks_keeps_the_old_list_when_the_file_does_not_parse]
        a = {"name": "A", "website_id": 1}
        started, stopped = [], []
        with tempfile.TemporaryDirectory() as directory:
            path = os.path.join(directory, "pager_config.json")
            with open(path, "w", encoding="utf-8") as handle:
                handle.write("{ not json")
            os.utime(path, (3000, 3000))
            running = {("A", 1): a}
            with self.assertLogs(generalized_monitor.logger, level="ERROR"):
                result = generalized_monitor.reload_checks(path, running, 1000, started.append, stopped.append)
            self.assertEqual(result, 3000)  # not tried again until the file changes again
            self.assertEqual((started, stopped, running), ([], [], {("A", 1): a}))

    def test_reload_checks_never_empties_a_running_checks_dict(self):
        # Tests [@ANCHOR: pager_duty:reload_checks]
        # Tests [@ANCHOR: pager_duty:test_reload_checks_never_empties_a_running_checks_dict]
        seen = []

        class Watched(dict):
            """Records every observable state a polling thread could read mid-reload."""

            def clear(self):
                super().clear()
                seen.append(dict(self))

            def __delitem__(self, key):
                super().__delitem__(key)
                seen.append(dict(self))

        with tempfile.TemporaryDirectory() as directory:
            path = os.path.join(directory, "pager_config.json")
            _write(path, [{"name": "A", "website_id": 1, "target": "new", "regex": "x"}], 2000)
            running = {("A", 1): Watched(name="A", website_id=1, target="old", old_only="y")}
            generalized_monitor.reload_checks(path, running, 1000, lambda c: None, lambda c: None)
            self.assertEqual(running[("A", 1)], {"name": "A", "website_id": 1, "target": "new", "regex": "x"})
            self.assertTrue(all(state.get("name") == "A" and "target" in state for state in seen), seen)


if __name__ == "__main__":
    unittest.main()
