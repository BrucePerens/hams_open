# SPDX-License-Identifier: AGPL-3.0-or-later
"""Tests of bench_runtime.py without a host: the wire reader, retry, series, stats and the audit-hook path checks.
Run by hand: python3 src/procedure/test_bench_runtime.py"""
import importlib.util
import io
import json
import os
import tempfile
import threading
import unittest
from pathlib import Path
from typing import Any
from unittest import mock

_spec = importlib.util.spec_from_file_location("bench_runtime_under_test", Path(__file__).with_name("bench_runtime.py"))
assert _spec is not None and _spec.loader is not None
rt: Any = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(rt)


def make_wire(lines):
    read_fd, write_fd = os.pipe()
    os.close(read_fd)
    data = "".join(line for line in lines if isinstance(line, str)).encode()
    return rt.Wire(write_fd, io.BytesIO(data))


class WireReaderTests(unittest.TestCase):
    # Tests [@ANCHOR: proc_py_wire_reader]
    def run_reader(self, lines, slot_id=1):
        wire = make_wire(lines)
        slot = {"event": threading.Event(), "reply": None}
        wire.pending[slot_id] = slot
        with mock.patch.object(rt.os, "_exit", side_effect=SystemExit(3)) as leave:
            with self.assertRaises(SystemExit):
                wire.reader()
        leave.assert_called_once_with(3)
        return wire, slot

    def test_reply_reaches_its_slot_and_junk_lines_are_skipped(self):
        reply = json.dumps({"op": "reply", "id": 1, "ok": True, "value": 5}) + "\n"
        wire, slot = self.run_reader(["not json\n", "\n", reply])
        self.assertEqual(slot["reply"]["value"], 5)
        self.assertTrue(slot["event"].is_set())

    # Tests [@ANCHOR: proc_py_host_input]
    def test_invalid_utf8_line_is_skipped(self):
        # The host input is read as bytes, so a line that is not UTF-8 is skipped like any other junk line.
        reply = json.dumps({"op": "reply", "id": 1, "ok": True}) + "\n"
        read_fd, write_fd = os.pipe()
        os.write(write_fd, b"\xff\xfe bad\n" + reply.encode())
        os.close(write_fd)
        wire = make_wire([])
        wire.in_file = rt.host_input(read_fd)
        slot: dict[str, Any] = {"event": threading.Event(), "reply": None}
        wire.pending[1] = slot
        with mock.patch.object(rt.os, "_exit", side_effect=SystemExit(3)):
            with self.assertRaises(SystemExit):
                wire.reader()
        os.close(read_fd)
        self.assertTrue(slot["event"].is_set())

    def test_json_that_is_not_an_object_does_not_stop_the_reader(self):
        # A host line like `[1]`, `5`, `null` or an unhashable id must not kill the reader thread: it would then never deliver
        # the reply or the cancel and every request would wait forever.
        reply = json.dumps({"op": "reply", "id": 1, "ok": True}) + "\n"
        junk = ["[1]\n", "5\n", "null\n", '"x"\n', '{"op":"reply","id":[1]}\n']
        wire, slot = self.run_reader(junk + [reply])
        self.assertTrue(slot["event"].is_set())

    def test_cancel_sets_the_event_with_its_reason(self):
        wire, _ = self.run_reader(['{"op":"cancel","reason":"time-out"}\n'])
        self.assertTrue(wire.cancel.is_set())
        self.assertEqual(wire.cancel_reason, "time-out")

    def test_reply_for_unknown_id_is_dropped(self):
        wire, slot = self.run_reader(['{"op":"reply","id":99}\n'])
        self.assertFalse(slot["event"].is_set())


class FakeWire:
    def __init__(self):
        self.sent: list[Any] = []
        self.cancel = threading.Event()
        self.cancel_reason = None

    def send(self, message):
        self.sent.append(message)


class ApiTests(unittest.TestCase):
    def setUp(self):
        self.fake = FakeWire()
        rt.WIRES[:] = [self.fake]
        rt.STATE["cleanup"] = False
        rt.STATE["cleanups"] = []
        self.addCleanup(rt.WIRES.clear)

    # Tests [@ANCHOR: proc_py_retry]
    def test_retry_gives_up_after_tries_and_raises_the_last_error(self):
        calls = []

        def failing():
            calls.append(1)
            raise rt.BenchError("t", "boom")

        with mock.patch.object(rt, "bench_sleep") as sleeper:
            with self.assertRaises(rt.BenchError):
                rt.bench_retry(failing, tries=3, delay=0.5, backoff=2.0)
        self.assertEqual(len(calls), 3)
        self.assertEqual([c.args[0] for c in sleeper.call_args_list], [0.5, 1.0])

    def test_retry_needs_one_try_and_ignores_other_exceptions(self):
        with self.assertRaises(ValueError):
            rt.bench_retry(lambda: 1, tries=0)
        with self.assertRaises(KeyError):
            rt.bench_retry(lambda: {"a": 1}["x"], tries=3)

    # Tests [@ANCHOR: proc_py_series]
    def test_series_lists_failed_points_and_stops_past_max_failed(self):
        def measure(i):
            if i in (1, 2):
                raise rt.BenchError("t", "bad")
            return i

        with mock.patch.object(rt, "bench_sleep"):
            result = rt.bench_series("s", 4, measure, retries=1)
        self.assertEqual(result["values"], [0.0, 3.0])
        self.assertEqual([f["index"] for f in result["failed"]], [1, 2])
        with self.assertRaises(rt.ProcedureFailure):
            rt.bench_series("s", 4, measure, retries=0, max_failed=1)

    def test_series_rejects_negative_retries(self):
        with self.assertRaises(ValueError):
            rt.bench_series("s", 2, lambda i: i, retries=-1)

    def test_series_cycles_once_per_point_then_gives_up(self):
        cycled = []

        def measure(i):
            raise rt.BenchError("t", "bad")

        result = rt.bench_series("s", 2, measure, retries=1, cycle=lambda: cycled.append(1), cycle_after=2)
        self.assertEqual(len(cycled), 2)
        self.assertEqual(len(result["failed"]), 2)
        self.assertIsNone(result["stats"])

    # Tests [@ANCHOR: proc_py_stats]
    def test_stats(self):
        self.assertEqual(rt.bench_stats([2, 4])["mean"], 3.0)
        self.assertEqual(rt.bench_stats([5])["std"], 0.0)
        with self.assertRaises(ValueError):
            rt.bench_stats([])

    # Tests [@ANCHOR: proc_py_sleep]
    def test_sleep_refuses_negative_and_non_finite_times(self):
        for bad in (-1, float("nan"), float("inf")):
            with self.assertRaises(ValueError):
                rt.bench_sleep(bad)

    def test_sleep_ends_early_with_cancelled(self):
        self.fake.cancel.set()
        self.fake.cancel_reason = "stop"
        with self.assertRaises(rt.BenchCancelled):
            rt.bench_sleep(30)

    # Tests [@ANCHOR: proc_py_strict_dumps]
    def test_strict_dumps_turns_nan_into_null(self):
        self.assertEqual(json.loads(rt.strict_dumps({"a": [float("nan"), (1, 2)]})), {"a": [None, [1, 2]]})


class PathTests(unittest.TestCase):
    # Tests [@ANCHOR: proc_py_open_refusal]
    def test_writes_outside_scratch_are_refused_reads_are_not(self):
        with tempfile.TemporaryDirectory() as d:
            scratch = os.path.realpath(d)
            inside = os.path.join(scratch, "x")
            self.assertIsNone(rt.open_refusal((inside, "w", 0), scratch))
            self.assertIn("outside", rt.open_refusal(("/etc/hosts-new", "w", 0), scratch))
            self.assertIsNone(rt.open_refusal(("/etc/hostname", "r", os.O_RDONLY), scratch))
            self.assertIn("outside", rt.open_refusal(("/tmp/zzz", "r", os.O_WRONLY | os.O_CREAT), scratch))

    def test_a_symlink_out_of_scratch_does_not_count_as_inside(self):
        with tempfile.TemporaryDirectory() as d:
            scratch = os.path.realpath(d)
            link = os.path.join(scratch, "escape")
            os.symlink("/etc", link)
            self.assertFalse(rt.path_inside(os.path.join(link, "passwd"), scratch))

    def test_device_nodes_are_refused_except_null(self):
        scratch = "/nonexistent-scratch"
        self.assertIsNone(rt.open_refusal(("/dev/null", "r", os.O_RDONLY), scratch))
        if os.path.exists("/dev/tty") or os.path.exists("/dev/console"):
            node = "/dev/tty" if os.path.exists("/dev/tty") else "/dev/console"
            self.assertIn("device node", rt.open_refusal((node, "r", os.O_RDONLY), scratch))

    # Tests [@ANCHOR: proc_py_check_source]
    def test_check_source_lists_literal_tool_names_and_reports_syntax_errors(self):
        with tempfile.TemporaryDirectory() as d:
            good = Path(d, "g.py")
            good.write_text("bench.call('a.b')\nbench.call(name)\nbench.call('c')\n")
            self.assertEqual(rt.check_source(str(good)), {"ok": True, "calls": ["a.b", "c"]})
            bad = Path(d, "b.py")
            bad.write_text("def (:\n")
            report = rt.check_source(str(bad))
            self.assertFalse(report["ok"])
            self.assertEqual(report["line"], 1)


if __name__ == "__main__":
    unittest.main()
