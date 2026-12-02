#!/usr/bin/env python3
# -*- coding: utf-8 -*-
# Copyright © Bruce Perens K6BP. All Rights Reserved.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Coverage of execute_job's command allowlists (restore_cmd, restore_drill) and of how a job's outcome is reported
(a non-zero exit is a failure, never a success; secrets stay out of logs)."""
import json
import os
import sys
import tempfile
import unittest
from unittest.mock import MagicMock, patch

sys.path.append(os.path.dirname(os.path.abspath(__file__)))
sys.path.append(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "hams_helpdesk", "daemon"))
import main as backup_worker  # noqa: E402
import pgbackrest_sidecar  # noqa: E402


def _run(payload, return_code=0, stdout="", body=None):
    """Runs execute_job over `payload` with Odoo and the subprocess mocked; returns (json2 mock, popen mock, ch)."""
    proc = MagicMock()
    proc.stdout.read.side_effect = [stdout, ""] if stdout else [""]
    proc.wait.return_value = return_code
    ch = MagicMock()
    with patch("main._json2_call") as j2, patch("main.shutil.which", return_value="/usr/bin/x"), patch(
        "main.subprocess.Popen", return_value=proc
    ) as popen, patch("main._prune_old_restores"):
        backup_worker.execute_job(ch, MagicMock(), MagicMock(), json.dumps(payload) if body is None else body)
    return j2, popen, ch


def _states(j2):
    return [c.kwargs["state"] for c in j2.call_args_list if c.args[:2] == ("backup.job", "report_state")]


def _failure_reports(j2):
    return [c for c in j2.call_args_list if c.args[:2] == ("backup.config", "report_backup_failure")]


class TestRestoreCmdAllowlist(unittest.TestCase):
    # Tests [@ANCHOR: backup_management:COMM_test_backup_worker_real]
    def _refused(self, cmd_args):
        j2, popen, ch = _run({"job_id": 1, "config_id": 2, "engine": "restore_cmd", "cmd_args": cmd_args})
        popen.assert_not_called()
        self.assertEqual(_states(j2), ["processing", "failed"])
        self.assertEqual(len(_failure_reports(j2)), 1)
        ch.basic_ack.assert_called_once()

    def test_a_binary_outside_the_allowlist_is_never_run(self):
        for cmd in (["rm", "-rf", "/"], ["/usr/bin/kopia", "restore", "a", "/var/lib/odoo/backups/x"], ["sh", "-c", "id"], [], "kopia", None):
            with self.subTest(cmd=cmd):
                self._refused(cmd)

    def test_kopia_restore_with_a_bad_shape_or_path_is_never_run(self):
        base = "/var/lib/odoo/backups"
        for cmd in (
            ["kopia", "snapshot", "delete", "abc", f"{base}/x"],
            ["kopia", "restore", "abc"],
            ["kopia", "restore", "abc", f"{base}/x", "--extra"],
            ["kopia", "restore", "--password=x", f"{base}/x"],
            ["kopia", "restore", "abc", f"{base}/../../etc"],
            ["kopia", "restore", "abc", "/etc/cron.d"],
            ["kopia", "restore", "abc", "/var/lib/odoo/backups_evil/x"],
            ["kopia", "restore", "abc", f"{base}/x;id"],
            ["kopia", "restore", "abc", f"{base}/$(id)"],
            ["kopia", "restore", "abc", "-rf"],
        ):
            with self.subTest(cmd=cmd):
                self._refused(cmd)

    def test_a_symlink_out_of_the_restore_base_is_refused(self):
        with tempfile.TemporaryDirectory() as d:
            link = os.path.join(d, "escape")
            os.symlink("/etc", link)
            self._refused(["kopia", "restore", "abc", link])

    def test_a_good_kopia_restore_runs_exactly_that_argv(self):
        cmd = ["kopia", "restore", "abc123", "/var/lib/odoo/backups/restore_9"]
        j2, popen, _ch = _run({"job_id": 1, "config_id": 2, "engine": "restore_cmd", "cmd_args": cmd})
        self.assertEqual(popen.call_args.args[0], cmd)
        self.assertFalse(popen.call_args.kwargs.get("shell"))
        self.assertEqual(_states(j2), ["processing", "done"])

    def test_pgbackrest_restore_arguments_are_checked(self):
        for cmd in (
            ["pgbackrest", "backup", "--stanza=main"],
            ["pgbackrest", "restore", "--stanza=main", "--delta"],
            ["pgbackrest", "restore", "--stanza=main", "stray"],
            ["pgbackrest", "restore", "--stanza=a b"],
            ["pgbackrest", "restore", "--stanza=main", "--pg1-path=/etc"],
            ["pgbackrest", "restore", "--stanza=main", "--set=1;id"],
            ["pgbackrest", "restore", "--stanza=main", "--set=$(id)"],
            ["pgbackrest", "restore", "--stanza=main\n"],
        ):
            with self.subTest(cmd=cmd):
                self._refused(cmd)

    def test_a_good_pgbackrest_restore_runs(self):
        cmd = ["pgbackrest", "restore", "--stanza=main", "--set=20250101-010101F"]
        _j2, popen, _ch = _run({"job_id": 1, "config_id": 2, "engine": "restore_cmd", "cmd_args": cmd})
        self.assertEqual(popen.call_args.args[0], cmd)


class TestRestoreDrillAllowlist(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.mkdtemp()
        self.addCleanup(__import__("shutil").rmtree, self.dir, True)
        self.base = os.path.realpath(self.dir)
        env = patch.dict(os.environ, {"BACKUP_WORKER_SCRIPTS_DIR": self.base})
        env.start()
        self.addCleanup(env.stop)

    def _script(self, name, mode=0o755):
        path = os.path.join(self.base, name)
        with open(path, "w") as f:
            f.write("#!/usr/bin/env python3\n")
        os.chmod(path, mode)
        return path

    def _drill(self, script):
        return _run({"job_id": 1, "config_id": 2, "engine": "restore_drill", "script": script})

    def test_a_script_outside_the_scripts_directory_is_never_run(self):
        outside = tempfile.NamedTemporaryFile(suffix=".py", delete=False)
        outside.close()
        os.chmod(outside.name, 0o755)
        self.addCleanup(os.remove, outside.name)
        for script in (outside.name, "/bin/sh", "", None, f"{self.base}/../{os.path.basename(outside.name)}"):
            with self.subTest(script=script):
                j2, popen, _ch = self._drill(script)
                popen.assert_not_called()
                self.assertEqual(_states(j2), ["processing", "failed"])

    def test_a_non_python_or_non_executable_script_is_never_run(self):
        for script in (self._script("drill.sh"), self._script("drill.py", 0o644)):
            with self.subTest(script=script):
                _j2, popen, _ch = self._drill(script)
                popen.assert_not_called()

    def test_a_symlink_that_leaves_the_scripts_directory_is_refused(self):
        link = os.path.join(self.base, "evil.py")
        os.symlink("/bin/true", link)
        _j2, popen, _ch = self._drill(link)
        popen.assert_not_called()

    def test_a_good_script_runs_and_a_pass_records_the_drill_time(self):
        script = self._script("drill.py")
        j2, popen, _ch = self._drill(script)
        self.assertEqual(popen.call_args.args[0], [script])
        self.assertEqual(len([c for c in j2.call_args_list if c.args[:2] == ("backup.config", "record_drill_time")]), 1)

    def test_a_failed_drill_does_not_record_the_drill_time(self):
        script = self._script("drill.py")
        j2, _popen, _ch = _run({"job_id": 1, "config_id": 2, "engine": "restore_drill", "script": script}, return_code=3)
        self.assertEqual(_states(j2), ["processing", "failed"])
        self.assertFalse([c for c in j2.call_args_list if c.args[:2] == ("backup.config", "record_drill_time")])
        self.assertEqual(len(_failure_reports(j2)), 1)


class TestAFailedRunIsNeverReportedAsSuccess(unittest.TestCase):
    def test_a_non_zero_exit_fails_the_job_pages_and_does_not_sync(self):
        for engine in ("kopia", "pgbackrest", "kopia_policy", "sync_snapshots"):
            with self.subTest(engine=engine):
                payload = {"job_id": 1, "config_id": 2, "engine": engine, "target_path": "main", "keep_daily": 0}
                with patch("main._run_pgbackrest_via_sidecar", return_value=(2, "boom")):
                    j2, _popen, ch = _run(payload, return_code=2, stdout="boom")
                self.assertEqual(_states(j2), ["processing", "failed"])
                self.assertEqual(len(_failure_reports(j2)), 1)
                self.assertFalse([c for c in j2.call_args_list if c.args[1] in ("action_sync_snapshots", "action_process_snapshot_data")])
                ch.basic_ack.assert_called_once()

    def test_a_missing_sidecar_return_code_is_a_failure(self):
        payload = {"job_id": 1, "config_id": 2, "engine": "pgbackrest", "target_path": "main"}
        with patch("main._run_pgbackrest_via_sidecar", return_value=(None, "")):
            j2, _popen, _ch = _run(payload)
        self.assertEqual(_states(j2), ["processing", "failed"])

    def test_the_failure_report_is_the_log_tail_only(self):
        payload = {"job_id": 1, "config_id": 2, "engine": "kopia", "target_path": "/d"}
        j2, _popen, _ch = _run(payload, return_code=1, stdout="x" * 2000 + "THE-END")
        message = _failure_reports(j2)[0].kwargs["message"]
        self.assertLess(len(message), 700)
        self.assertIn("THE-END", message)

    def test_unparseable_sync_output_reports_a_failure_instead_of_silence(self):
        payload = {"job_id": 1, "config_id": 2, "engine": "sync_snapshots", "config_engine": "kopia", "target_path": "x"}
        j2, _popen, _ch = _run(payload, stdout="not json at all")
        reports = _failure_reports(j2)
        self.assertEqual(len(reports), 1)
        self.assertIn("Sync Parse Error", reports[0].kwargs["message"])
        self.assertFalse([c for c in j2.call_args_list if c.args[1] == "action_process_snapshot_data"])

    def test_good_sync_output_is_handed_to_odoo_with_the_engine(self):
        payload = {"job_id": 1, "config_id": 2, "engine": "sync_snapshots", "config_engine": "kopia", "target_path": "x"}
        j2, _popen, _ch = _run(payload, stdout='[{"id": "s1"}]')
        call = [c for c in j2.call_args_list if c.args[1] == "action_process_snapshot_data"][0]
        self.assertEqual(call.kwargs["data"], [{"id": "s1"}])
        self.assertEqual(call.kwargs["engine"], "kopia")

    def test_a_successful_backup_asks_odoo_to_sync_snapshots(self):
        j2, _popen, _ch = _run({"job_id": 1, "config_id": 2, "engine": "kopia", "target_path": "/d"})
        self.assertTrue([c for c in j2.call_args_list if c.args[1] == "action_sync_snapshots"])
        self.assertFalse(_failure_reports(j2))

    def test_a_step_after_done_that_fails_is_still_logged_and_paged(self):
        # Tests [@ANCHOR: backup_management:narrow_write_calls]
        # Odoo refuses to flip a done job to failed (report_state, #3645). The failure of the step after the job was reported done
        # (the snapshot sync) must still reach the job log and the configuration's failure report, and the message be acked.
        state = {}

        def odoo(model, method, **kwargs):
            if method == "report_state":
                if state.get("job") == "done" and kwargs["state"] != "done":
                    raise backup_worker.OdooAPIError("JSON-2 API HTTP Error 400: Job 1 is already done")
                state["job"] = kwargs["state"]
            if method == "action_sync_snapshots":
                raise backup_worker.OdooAPIError("JSON-2 API HTTP Error 500: sync failed")
            return True

        proc = MagicMock()
        proc.stdout.read.side_effect = [""]
        proc.wait.return_value = 0
        ch = MagicMock()
        with patch("main._json2_call", side_effect=odoo) as j2, patch("main.shutil.which", return_value="/usr/bin/x"), patch(
            "main.subprocess.Popen", return_value=proc
        ), patch("main._prune_old_restores"):
            backup_worker.execute_job(ch, MagicMock(), MagicMock(), json.dumps({"job_id": 1, "config_id": 2, "engine": "kopia", "target_path": "/d"}))
        self.assertEqual(len(_failure_reports(j2)), 1)
        self.assertTrue([c for c in j2.call_args_list if c.args[1] == "append_log" and "Worker Error" in c.kwargs["text_chunk"]])
        ch.basic_ack.assert_called_once()

    def test_a_missing_binary_fails_the_job(self):
        with patch("main._json2_call") as j2, patch("main.shutil.which", return_value=None), patch("main.subprocess.Popen") as popen:
            backup_worker.execute_job(MagicMock(), MagicMock(), MagicMock(), json.dumps({"job_id": 1, "config_id": 2, "engine": "kopia", "target_path": "/d"}))
        popen.assert_not_called()
        self.assertEqual(_states(j2), ["processing", "failed"])


class TestMalformedMessages(unittest.TestCase):
    def test_invalid_json_is_acked_and_dropped(self):
        j2, popen, ch = _run(None, body="{nope")
        ch.basic_ack.assert_called_once()
        j2.assert_not_called()
        popen.assert_not_called()

    def test_a_message_without_job_id_or_engine_is_acked_and_logs_no_secret(self):
        with self.assertLogs("backup_worker", level="ERROR") as logs:
            j2, popen, ch = _run({"engine": "kopia", "secret_key": "TOPSECRET", "kopia_password": "PW"})
        ch.basic_ack.assert_called_once()
        popen.assert_not_called()
        self.assertNotIn("TOPSECRET", "\n".join(logs.output))
        self.assertNotIn("PW", "\n".join(logs.output))

    def test_an_unknown_engine_fails_the_job(self):
        j2, popen, _ch = _run({"job_id": 1, "config_id": 2, "engine": "format_disk"})
        popen.assert_not_called()
        self.assertEqual(_states(j2), ["processing", "failed"])

    def test_secrets_never_reach_the_info_log_of_a_job(self):
        payload = {"job_id": 1, "config_id": 2, "engine": "kopia", "target_path": "/d", "kopia_password": "PW-SECRET"}
        with self.assertLogs("backup_worker", level="INFO") as logs:
            _run(payload)
        self.assertNotIn("PW-SECRET", "\n".join(logs.output))


class TestSidecarAllowlistBypasses(unittest.TestCase):
    # Tests [@ANCHOR: backup_management:COMM_pgbackrest_sidecar_validate_request]
    # The sidecar runs as root and then as postgres: nothing outside its fixed argv shapes may reach pgbackrest.
    def setUp(self):
        self.sidecar = pgbackrest_sidecar

    def test_unlisted_options_binaries_operations_and_shell_metacharacters_are_refused(self):
        base = ["pgbackrest", "backup", "--stanza=a"]
        for cmd in (
            ["sh", "-c", "id"],
            ["/usr/bin/pgbackrest", "backup", "--stanza=a"],
            ["pgbackrest", "restore", "--stanza=a"],
            ["pgbackrest", "expire", "--stanza=a"],
            ["pgbackrest", "stanza-delete", "--stanza=a"],
            base + ["--repo1-cmd=evil"],
            base + ["--config=/opt/evil"],
            base + ["--output=json"],
            base + ["--repo1-path="],
            base + ["--repo1-s3-endpoint=h;id"],
            base + ["--repo1-s3-region=$(id)"],
            base + ["--repo1-s3-bucket=a b"],
            base + ["--type=full\n"],
            base + ["--repo=1\n"],
            base + ["--repo1-retention-full=3\n"],
            ["pgbackrest", "backup", "--stanza=a\n"],
            ["pgbackrest", "backup", "--stanza=a;id"],
            ["pgbackrest", "backup"],
            ["pgbackrest"],
            [],
            "pgbackrest backup --stanza=a",
        ):
            with self.subTest(cmd=cmd):
                with self.assertRaises(ValueError):
                    self.sidecar._validate_request_cmd(cmd)

    def test_the_only_environment_a_request_may_carry_is_the_two_repo_keys(self):
        for env in ({"PATH": "/opt/x"}, {"LD_PRELOAD": "/opt/x.so"}, {"PGBACKREST_REPO1_S3_KEY": 5}, [], None):
            with self.subTest(env=env):
                with self.assertRaises(ValueError):
                    self.sidecar._validate_request_env(env)
        self.sidecar._validate_request_env({"PGBACKREST_REPO1_S3_KEY": "k", "PGBACKREST_REPO1_S3_KEY_SECRET": "s"})

    def test_a_request_with_a_non_string_argument_fails_that_job_and_runs_nothing(self):
        with tempfile.TemporaryDirectory() as d, patch.object(self.sidecar, "SPOOL_DIR", d), patch.object(
            self.sidecar.subprocess, "run"
        ) as run:
            with open(os.path.join(d, "request-7.json"), "w") as f:
                json.dump({"cmd": ["pgbackrest", "backup", "--stanza=a", 5], "env": {}}, f)
            self.sidecar.main()
            run.assert_not_called()
            with open(os.path.join(d, "result-7.json")) as f:
                self.assertEqual(json.load(f)["return_code"], 1)


if __name__ == "__main__":
    unittest.main()
