# SPDX-License-Identifier: AGPL-3.0-or-later
"""Tests of the Power class of power_cycle_stress.py (no hardware: the shell and uhubctl calls are replaced)."""
import importlib.util
import os
import sys
import types
import unittest
from typing import Any

HERE = os.path.dirname(os.path.abspath(__file__))
SPEC = importlib.util.spec_from_file_location("power_cycle_stress", os.path.join(HERE, "power_cycle_stress.py"))
assert SPEC is not None and SPEC.loader is not None
pcs: Any = importlib.util.module_from_spec(SPEC)
sys.modules["power_cycle_stress"] = pcs
SPEC.loader.exec_module(pcs)


def args(**kw):
    base = dict(backend="none", location="2", port="1", uhubctl_extra="", sysfs_disable="/x", cmd_off="off-it", cmd_on="on-it")
    base.update(kw)
    return types.SimpleNamespace(**base)


class PowerTest(unittest.TestCase):
    # Tests [@ANCHOR: power_cycle_stress_power]
    def test_none_backend_does_nothing_and_succeeds(self):
        power = pcs.Power(args(backend="none"))
        self.assertEqual(power.off(), (True, ""))
        self.assertEqual(power.on(), (True, ""))

    # Tests [@ANCHOR: power_cycle_stress_power]
    def test_unknown_backend_is_a_failure(self):
        power = pcs.Power(args(backend="bogus"))
        self.assertEqual(power.off(), (False, "unknown backend"))
        self.assertEqual(power.on(), (False, "unknown backend"))

    # Tests [@ANCHOR: power_cycle_stress_power]
    def test_uhubctl_and_cmd_backends_build_the_command_and_report_the_exit_status(self):
        calls = []

        def fake_run(cmd, timeout):
            calls.append(cmd)
            return 0, "ok", ""

        original = pcs.run
        pcs.run = fake_run
        try:
            self.assertEqual(pcs.Power(args(backend="uhubctl", uhubctl_extra="-N")).off(), (True, "ok"))
            self.assertEqual(pcs.Power(args(backend="cmd")).on(), (True, "ok"))
        finally:
            pcs.run = original
        self.assertEqual(calls[0], ["uhubctl", "-l", "2", "-p", "1", "-a", "off", "-N"])
        self.assertEqual(calls[1], ["on-it"])

    # Tests [@ANCHOR: power_cycle_stress_power]
    def test_sysfs_backend_never_puts_the_path_in_shell_text(self):
        calls = []

        def fake_run(cmd, timeout, stdin=None):
            calls.append((cmd, stdin))
            return 0, "", ""

        original = pcs.run
        pcs.run = fake_run
        try:
            power = pcs.Power(args(backend="sysfs", sysfs_disable="/sys/x; touch /tmp/pwn"))
            self.assertEqual(power.off(), (True, ""))
            self.assertEqual(power.on(), (True, ""))
        finally:
            pcs.run = original
        self.assertEqual(calls[0], (["sudo", "-n", "tee", "/sys/x; touch /tmp/pwn"], "1\n"))
        self.assertEqual(calls[1][1], "0\n")

    def test_run_reports_a_missing_program_as_a_failed_step(self):
        rc, out, err = pcs.run(["/nonexistent/uhubctl-x"], timeout=5)
        self.assertEqual((rc, out), (127, ""))
        self.assertIn("No such file", err)


def iter_args(**kw):
    base = dict(
        backend="none", model="rsp2", coldcheck="./cc", running=False, hammer=1, check_timeout=5,
        gone_timeout=1, appear_timeout=0, off_seconds=0, settle_seconds=0, allow_stay_on_bus=False,
    )
    base.update(kw)
    return types.SimpleNamespace(**base)


class IterationTest(unittest.TestCase):
    """one_iteration and wait_for without hardware: run, the device list and sleep are replaced."""

    def setUp(self):
        self.saved = (pcs.run, pcs.sdrplay_devices, pcs.time.sleep)
        pcs.time.sleep = lambda s: None
        self.addCleanup(self.restore)

    def restore(self):
        pcs.run, pcs.sdrplay_devices, pcs.time.sleep = self.saved

    def test_coldcheck_json_ok_is_a_pass_and_garbage_is_a_failure(self):
        pcs.run = lambda cmd, timeout=60, stdin=None: (0, 'noise\n{"ok": true}\n', "")
        rec = pcs.one_iteration(iter_args(), pcs.Power(iter_args()), 1)
        self.assertTrue(rec["ok"])
        pcs.run = lambda cmd, timeout=60, stdin=None: (1, "segfault", "")
        rec = pcs.one_iteration(iter_args(), pcs.Power(iter_args()), 2)
        self.assertFalse(rec["ok"])
        self.assertIn("no JSON from coldcheck", rec["error"])

    def test_hammer_zero_is_a_reported_failure_not_a_crash(self):
        # Red before the fix: bad[0] on an empty list raised IndexError and the whole stress run died.
        pcs.run = lambda cmd, timeout=60, stdin=None: (0, '{"ok": true}', "")
        rec = pcs.one_iteration(iter_args(hammer=0), pcs.Power(iter_args()), 1)
        self.assertFalse(rec["ok"])
        self.assertIn("no coldcheck run", rec["error"])

    def test_hammer_stops_at_the_first_failing_check(self):
        outs = iter(['{"ok": true}', '{"ok": false, "error": "x"}', '{"ok": true}'])
        pcs.run = lambda cmd, timeout=60, stdin=None: (0, next(outs), "")
        rec = pcs.one_iteration(iter_args(hammer=3), pcs.Power(iter_args()), 1)
        self.assertEqual(len(rec["checks"]), 2)
        self.assertIn("coldcheck failed", rec["error"])

    def test_receiver_that_stays_on_the_bus_after_power_off_is_a_failure(self):
        a = iter_args(backend="cmd", cmd_off="off", cmd_on="on", gone_timeout=0.05)
        pcs.run = lambda cmd, timeout=60, stdin=None: (0, "", "")
        pcs.sdrplay_devices = lambda: [("3010", "0200", "/x")]
        rec = pcs.one_iteration(a, pcs.Power(a), 1)
        self.assertFalse(rec["ok"])
        self.assertIn("did not leave the bus", rec["error"])

    def test_wrong_pid_and_warm_bcd_after_power_on_are_failures(self):
        a = iter_args(backend="cmd", cmd_off="off", cmd_on="on", appear_timeout=1)
        pcs.run = lambda cmd, timeout=60, stdin=None: (0, '{"ok": true}', "")
        states = iter([[], [("3000", "0200", "/x")]])
        pcs.sdrplay_devices = lambda: next(states)
        rec = pcs.one_iteration(a, pcs.Power(a), 1)
        self.assertIn("wrong USB ID", rec["error"])
        states = iter([[], [("3010", "0201", "/x")]])
        pcs.sdrplay_devices = lambda: next(states)
        rec = pcs.one_iteration(a, pcs.Power(a), 2)
        self.assertIn("not in the cold state", rec["error"])

    def test_receiver_that_never_enumerates_ends_the_wait(self):
        a = iter_args(backend="cmd", cmd_off="off", cmd_on="on", appear_timeout=0.05)
        pcs.run = lambda cmd, timeout=60, stdin=None: (0, "", "")
        states: Any = iter([[]])
        pcs.sdrplay_devices = lambda: next(states, [])
        rec = pcs.one_iteration(a, pcs.Power(a), 1)
        self.assertIn("did not enumerate", rec["error"])

    def test_wait_for_returns_none_at_the_timeout(self):
        self.assertIsNone(pcs.wait_for(lambda: None, 0.05))
        self.assertEqual(pcs.wait_for(lambda: "v", 1), "v")

    # Tests [@ANCHOR: power_cycle_stress_power]
    def test_power_off_failure_is_reported_with_its_output(self):
        a = iter_args(backend="cmd", cmd_off="off", cmd_on="on")
        pcs.run = lambda cmd, timeout=60, stdin=None: (2, "", "no relay")
        rec = pcs.one_iteration(a, pcs.Power(a), 1)
        self.assertEqual(rec["error"], "power off failed: no relay")


class MainArgumentsTest(unittest.TestCase):
    def run_main(self, argv):
        saved = sys.argv
        sys.argv = ["power_cycle_stress.py"] + argv
        try:
            with self.assertRaises(SystemExit) as caught:
                pcs.main()
        finally:
            sys.argv = saved
        return caught.exception.code

    def test_a_backend_missing_its_options_is_a_usage_error(self):
        for argv in (["--backend", "uhubctl"], ["--backend", "sysfs"], ["--backend", "cmd", "--cmd-off", "x"]):
            self.assertEqual(self.run_main(["--coldcheck", "cc"] + argv), 2)

    def test_an_unbalanced_quote_in_a_cmd_option_is_a_usage_error(self):
        # Red before the fix: shlex.split raised ValueError in the middle of a run, after the receiver was already powered off.
        argv = ["--coldcheck", "cc", "--backend", "cmd", "--cmd-off", "echo 'x", "--cmd-on", "on"]
        self.assertEqual(self.run_main(argv), 2)


if __name__ == "__main__":
    unittest.main()
