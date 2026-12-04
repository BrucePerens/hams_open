# SPDX-License-Identifier: GPL-2.0-or-later
"""Tests for hams-node-station-id: it reads the kernel-log form of the hams_boundary station-ID log (prefix "hams-station-id ", as from
nf_log_syslog or ulogd's nflog group 97 output) and writes one line per new flow toward RF with the time, the owner's callsign and the flow."""

import os
import pathlib
import subprocess
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
SCRIPT = HERE.parent / "files" / "usr" / "sbin" / "hams-node-station-id"

FLOW4 = "Dec  4 10:00:01 node kernel: [ 12.3] hams-station-id IN=br-lan OUT=br-dtdlink MAC=aa SRC=10.1.2.3 DST=10.9.8.7 LEN=60 TTL=63 ID=1 DF PROTO=TCP SPT=40000 DPT=80 WINDOW=64240 SYN"
FLOW6 = "hams-station-id IN=hams0 OUT=br-dtdlink SRC=2001:db8:ab40::5 DST=2001:db8:ab50::9 LEN=80 PROTO=UDP SPT=5000 DPT=53 LEN=20"
sys.path.insert(0, str(HERE.parents[2] / "ham_tls"))
import ham_boundary  # noqa: E402

STAMP = r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ"


class StationIdTests(unittest.TestCase):
    def run_script(self, lines, owner="w1aw\n"):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = pathlib.Path(tmp.name)
        if owner is not None:
            (root / "owner").write_text(owner)
        out = root / "station-id.log"
        env = dict(os.environ, HAMS_NODE_STATE=str(root), HAMS_NODE_STATION_ID_LOG=str(out))
        result = subprocess.run(["sh", str(SCRIPT)], input="\n".join(lines) + "\n", env=env, capture_output=True, text=True)
        return result, (out.read_text().splitlines() if out.exists() else [])

    def test_a_flow_toward_rf_is_recorded_with_time_callsign_and_flow(self):
        result, log = self.run_script([FLOW4, FLOW6])
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(len(log), 2)
        self.assertRegex(log[0], r"^%s W1AW 10\.1\.2\.3 -> 10\.9\.8\.7 TCP/80$" % STAMP)
        self.assertRegex(log[1], r"^%s W1AW 2001:db8:ab40::5 -> 2001:db8:ab50::9 UDP/53$" % STAMP)

    def test_other_log_lines_are_ignored(self):
        junk = ["kernel: other: IN=br-lan OUT=br-wan SRC=1.1.1.1 DST=2.2.2.2 PROTO=TCP DPT=80",
                "hams-station-id: W1AW 10.0.0.1 -> 10.0.0.2 TCP/80",  # our own output, if it were logged: no feedback
                "hams-station-id IN=a OUT=b PROTO=TCP DPT=80", ""]
        result, log = self.run_script(junk)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(log, [])

    def test_without_an_owner_callsign_nothing_is_recorded_and_it_fails(self):
        result, log = self.run_script([FLOW4], owner=None)
        self.assertEqual(result.returncode, 1)
        self.assertEqual(log, [])
        self.assertIn("callsign", result.stderr)

    def test_a_bad_callsign_file_is_refused(self):
        result, log = self.run_script([FLOW4], owner="W1AW; rm -rf /\n")
        self.assertEqual(result.returncode, 1)
        self.assertEqual(log, [])

    def test_the_log_is_rotated_when_it_grows_past_the_cap(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = pathlib.Path(tmp.name)
        (root / "owner").write_text("W1AW\n")
        out = root / "log"
        out.write_text("x" * 200 + "\n")
        env = dict(os.environ, HAMS_NODE_STATE=str(root), HAMS_NODE_STATION_ID_LOG=str(out), HAMS_NODE_STATION_ID_MAX="100")
        subprocess.run(["sh", str(SCRIPT)], input=FLOW4 + "\n", env=env, check=True, capture_output=True, text=True)
        self.assertEqual((root / "log.1").read_text(), "x" * 200 + "\n")
        self.assertEqual(len(out.read_text().splitlines()), 1)

    def test_the_boundary_log_prefix_is_the_one_the_script_reads(self):
        for backend in ("nflog", "syslog"):
            self.assertIn('prefix "hams-station-id "', ham_boundary.render_ruleset({"log_backend": backend}))
        self.assertIn("hams-station-id ", SCRIPT.read_text())


class InitTests(unittest.TestCase):
    def start(self, owner):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = pathlib.Path(tmp.name)
        if owner is not None:
            (root / "owner").write_text(owner)
        init = pathlib.Path(__file__).resolve().parent.parent / "files" / "etc" / "init.d" / "hams-node-station-id"
        script = 'procd_open_instance() { echo open >> "$R/log"; }\nprocd_close_instance() { :; }\nprocd_set_param() { echo "$*" >> "$R/log"; }\nlogger() { :; }\n. "%s"\nstart_service' % init
        subprocess.run(["sh", "-c", script], env=dict(os.environ, R=str(root), HAMS_NODE_OWNER=str(root / "owner")), check=True)
        return (root / "log").read_text() if (root / "log").exists() else ""

    def test_a_valid_owner_starts_the_service_with_respawn(self):
        log = self.start("w1aw\n")
        self.assertIn("respawn", log)
        self.assertIn("command /usr/sbin/hams-node-station-id follow", log)  # one process tree for procd, not a `sh -c "logread | ..."` pipeline

    def test_stopping_follow_ends_its_logread_child_too(self):
        import signal, time
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = pathlib.Path(tmp.name)
        (root / "owner").write_text("w1aw\n")
        (root / "bin").mkdir()
        fake = root / "bin" / "logread"
        fake.write_text('#!/bin/sh\necho $$ > "%s/logread.pid"\nexec sleep 60\n' % root)
        fake.chmod(0o755)
        env = dict(os.environ, PATH="%s:%s" % (root / "bin", os.environ["PATH"]), HAMS_NODE_STATE=str(root), HAMS_NODE_STATE_RUN=str(root),
                   HAMS_NODE_STATION_ID_LOG=str(root / "log"))
        proc = subprocess.Popen(["sh", str(SCRIPT), "follow"], env=env)
        for _ in range(100):
            if (root / "logread.pid").exists() and (root / "logread.pid").read_text().strip():
                break
            time.sleep(0.05)
        child = int((root / "logread.pid").read_text())
        os.kill(child, 0)  # alive while the service runs
        proc.send_signal(signal.SIGTERM)
        self.assertEqual(proc.wait(timeout=10), 0)
        for _ in range(100):
            try:
                os.kill(child, 0)
            except ProcessLookupError:
                break
            time.sleep(0.05)
        else:
            self.fail("logread was left running after the service stopped")
        self.assertEqual([p.name for p in root.glob("hams-station-id.*")], [])

    def test_a_bad_or_missing_owner_starts_nothing_so_respawn_cannot_loop(self):
        for owner in ("not a call!\n", "\n", None):
            self.assertEqual(self.start(owner), "", owner)


if __name__ == "__main__":
    unittest.main()
