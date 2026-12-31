#!/usr/bin/env python3
# -*- coding: utf-8 -*-
# Copyright © Bruce Perens K6BP. All Rights Reserved.
# SPDX-License-Identifier: AGPL-3.0-or-later

import importlib.util
import io
import json
import os
import shutil
import http.client
import socketserver
import sys
import tempfile
import threading
import time
import unittest
import urllib.error
from http.server import BaseHTTPRequestHandler, HTTPServer
from unittest.mock import MagicMock, patch

sys.path.append(os.path.dirname(os.path.abspath(__file__)))
# main.py imports exception_reporter, which production finds through PYTHONPATH=/opt/hams/daemons.
sys.path.append(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "hams_helpdesk", "daemon"))
import main as backup_worker  # noqa: E402
import pgbackrest_sidecar  # noqa: E402


class TestCommandLineIsNeverLogged(unittest.TestCase):
    def test_describe_command_gives_the_program_and_an_argument_count_only(self):
        # Tests [@ANCHOR: backup_management:describe_command]
        # [@ANCHOR: backup_management:test_describe_command_gives_the_program_and_an_argument_count_only]
        text = backup_worker._describe_command(["/usr/bin/kopia", "repository", "connect", "--password=hunter2"])
        self.assertEqual(text, "kopia with 3 argument(s)")
        self.assertNotIn("hunter2", text)

    def test_describe_command_of_a_bare_program(self):
        self.assertEqual(backup_worker._describe_command(["pgbackrest"]), "pgbackrest with 0 argument(s)")


class TestRabbitMQCredentialFailFast(unittest.TestCase):
    def test_01_missing_both_raises(self):
        with patch.object(backup_worker, "RMQ_USER", None), patch.object(
            backup_worker, "RMQ_PASS", None
        ):
            with self.assertRaises(RuntimeError):
                backup_worker._require_rabbitmq_credentials()

    def test_02_missing_user_only_raises(self):
        with patch.object(backup_worker, "RMQ_USER", None), patch.object(
            backup_worker, "RMQ_PASS", "somepass"
        ):
            with self.assertRaises(RuntimeError):
                backup_worker._require_rabbitmq_credentials()

    def test_03_missing_pass_only_raises(self):
        with patch.object(backup_worker, "RMQ_USER", "someuser"), patch.object(
            backup_worker, "RMQ_PASS", None
        ):
            with self.assertRaises(RuntimeError):
                backup_worker._require_rabbitmq_credentials()

    def test_04_never_falls_back_to_guest_guest(self):
        # The whole point of the check: even the literal string "guest"
        # for both must pass through unmodified if explicitly set -- this
        # test only asserts the function doesn't itself substitute a
        # default; it does not endorse guest/guest as a real credential.
        with patch.object(backup_worker, "RMQ_USER", "guest"), patch.object(
            backup_worker, "RMQ_PASS", "guest"
        ):
            backup_worker._require_rabbitmq_credentials()  # must not raise

    def test_05_both_set_does_not_raise(self):
        with patch.object(backup_worker, "RMQ_USER", "real_user"), patch.object(
            backup_worker, "RMQ_PASS", "real_pass"
        ):
            backup_worker._require_rabbitmq_credentials()  # must not raise


# [@ANCHOR: backup_management:COMM_test_strip_endpoint_scheme]
class TestStripEndpointScheme(unittest.TestCase):
    # Tests [@ANCHOR: backup_management:COMM_strip_endpoint_scheme]

    def test_01_empty_endpoint(self):
        self.assertEqual(backup_worker._strip_endpoint_scheme(""), ("", False))
        self.assertEqual(backup_worker._strip_endpoint_scheme(None), ("", False))

    def test_02_https_scheme_stripped_tls_stays_enabled(self):
        host, disable_tls = backup_worker._strip_endpoint_scheme(
            "https://s3.us-west-002.backblazeb2.com"
        )
        self.assertEqual(host, "s3.us-west-002.backblazeb2.com")
        self.assertFalse(disable_tls)

    def test_03_http_scheme_stripped_tls_disabled(self):
        host, disable_tls = backup_worker._strip_endpoint_scheme(
            "http://minio.internal:9000"
        )
        self.assertEqual(host, "minio.internal:9000")
        self.assertTrue(disable_tls)

    def test_04_bare_host_passes_through(self):
        host, disable_tls = backup_worker._strip_endpoint_scheme("s3.amazonaws.com")
        self.assertEqual(host, "s3.amazonaws.com")
        self.assertFalse(disable_tls)

    def test_05_trailing_slash_stripped(self):
        host, _ = backup_worker._strip_endpoint_scheme("https://example.com/")
        self.assertEqual(host, "example.com")


# [@ANCHOR: backup_management:COMM_test_pgbackrest_s3_repo_args]
class TestPgbackrestS3RepoArgs(unittest.TestCase):
    # Tests [@ANCHOR: backup_management:COMM_pgbackrest_s3_repo_args]

    # Tests [@ANCHOR: backup_management_backup_config_backup_config]
    def test_01_builds_real_repo1_flags_no_secrets(self):
        config = {
            "storage_type": "s3",
            "bucket_name": "my-bucket",
            "endpoint_url": "https://s3.amazonaws.com",
            "access_key": "AKIASECRETLOOKING",
            "secret_key": "topsecretvalue",
        }
        args = backup_worker._pgbackrest_s3_repo_args(config, "mystanza")
        self.assertIn("--repo1-type=s3", args)
        self.assertIn("--repo1-s3-bucket=my-bucket", args)
        self.assertIn("--repo1-s3-endpoint=s3.amazonaws.com", args)
        self.assertIn("--repo1-s3-region=us-east-1", args)
        self.assertIn("--repo1-path=/mystanza", args)
        # The whole point: access_key/secret_key must never appear in argv --
        # pgbackrest's real CLI refuses them there outright, and this is also
        # what keeps them out of main.py's own "Executing: %s" argv log line.
        joined = " ".join(args)
        self.assertNotIn("AKIASECRETLOOKING", joined)
        self.assertNotIn("topsecretvalue", joined)
        self.assertNotIn("--repo1-s3-key", joined)

    def test_02_b2_uses_s3_compatible_endpoint(self):
        config = {
            "storage_type": "b2",
            "bucket_name": "b2-bucket",
            "endpoint_url": "https://s3.us-west-002.backblazeb2.com",
        }
        args = backup_worker._pgbackrest_s3_repo_args(config, "b2stanza")
        self.assertIn("--repo1-type=s3", args)
        self.assertIn(
            "--repo1-s3-endpoint=s3.us-west-002.backblazeb2.com", args
        )

    def test_03_region_override_honored(self):
        config = {"bucket_name": "b", "region": "eu-central-1"}
        args = backup_worker._pgbackrest_s3_repo_args(config, "stanza")
        self.assertIn("--repo1-s3-region=eu-central-1", args)

    def test_04_missing_endpoint_omits_flag(self):
        config = {"bucket_name": "b"}
        args = backup_worker._pgbackrest_s3_repo_args(config, "stanza")
        self.assertTrue(all(not a.startswith("--repo1-s3-endpoint") for a in args))


# [@ANCHOR: backup_management:COMM_test_pgbackrest_requires_sidecar]
class TestPgbackrestRequiresSidecar(unittest.TestCase):
    # Tests [@ANCHOR: backup_management:COMM_pgbackrest_requires_sidecar]

    def test_backup_requires_sidecar(self):
        self.assertTrue(
            backup_worker._pgbackrest_requires_sidecar(
                ["pgbackrest", "backup", "--stanza=hams_prod"]
            )
        )

    def test_info_requires_sidecar(self):
        # "info" is read-only, but it must read /etc/pgbackrest/pgbackrest.conf,
        # which holds the encrypted repository's passphrase and is mode 0640
        # root:postgres, so the unprivileged daemon cannot run it.
        self.assertTrue(
            backup_worker._pgbackrest_requires_sidecar(
                ["pgbackrest", "info", "--stanza=hams_prod", "--output=json"]
            )
        )

    def test_restore_does_not_require_sidecar(self):
        # Deliberately not delegated yet -- restore remains a manual admin
        # operation (see main.py's own comment on _PGBACKREST_PRIVILEGED_OPS).
        self.assertFalse(
            backup_worker._pgbackrest_requires_sidecar(
                ["pgbackrest", "restore", "--stanza=hams_prod", "--set=latest"]
            )
        )

    def test_non_pgbackrest_cmd_does_not_require_sidecar(self):
        self.assertFalse(backup_worker._pgbackrest_requires_sidecar(["kopia", "snapshot", "create"]))

    def test_empty_cmd_does_not_require_sidecar(self):
        self.assertFalse(backup_worker._pgbackrest_requires_sidecar([]))


# [@ANCHOR: backup_management:COMM_test_run_pgbackrest_via_sidecar]
class TestRunPgbackrestViaSidecar(unittest.TestCase):
    # Tests [@ANCHOR: backup_management:COMM_pgbackrest_privileged_sidecar]
    #
    # Exercises the real filesystem protocol (request/result JSON files, not
    # a mocked subprocess) -- this function's whole job is that protocol, not
    # anything subprocess-shaped itself; the privileged side of it is covered
    # by TestPgbackrestSidecarScript below.

    def setUp(self):
        self._tmpdir = tempfile.mkdtemp(prefix="pgbackrest_sidecar_test_")
        self._patchers = [
            patch.object(backup_worker, "PGBACKREST_SPOOL_DIR", self._tmpdir),
            patch.object(backup_worker, "PGBACKREST_SIDECAR_POLL_INTERVAL", 0.01),
            patch.object(backup_worker, "PGBACKREST_SIDECAR_TIMEOUT", 1),
        ]
        for p in self._patchers:
            p.start()
            self.addCleanup(p.stop)

    def _write_result(self, job_id, return_code, output):
        # Write-then-rename, matching the real sidecar's own atomic-write
        # convention for request_path -- a plain in-place write left a real
        # race in this test helper: _run_pgbackrest_via_sidecar's polling
        # loop can observe result_path existing (os.path.exists) the
        # instant this thread creates it, before the json.dump() below has
        # written any bytes, and read back an empty/partial file. Harmless
        # with a real time.sleep() between polls (slow enough the write
        # always finishes first in practice) but reliably reproducible once
        # a mocked channel.connection.process_data_events() makes the real
        # polling loop spin far faster than any real wait ever would.
        result_path = os.path.join(self._tmpdir, f"result-{job_id}.json")
        tmp_path = result_path + f".tmp-{os.getpid()}-{threading.get_ident()}"
        with open(tmp_path, "w") as f:
            json.dump({"return_code": return_code, "output": output}, f)
        os.rename(tmp_path, result_path)

    def _wait_for_file(self, path):
        # Poll briefly for a file the way the real .path unit's own trigger
        # does, then act -- simplest way to exercise the real polling loop in
        # _run_pgbackrest_via_sidecar without a real systemd unit in this
        # unit test.
        for _ in range(6000):  # a 30 s deadline, only reached when the file never appears
            if os.path.exists(path):
                return
            time.sleep(0.005)

    def test_writes_a_request_file_and_returns_the_sidecars_result(self):
        def fake_sidecar():
            self._wait_for_file(os.path.join(self._tmpdir, "request-99.json"))
            self._write_result(99, 0, "backup complete: full backup size = 1.2GB")

        threading.Thread(target=fake_sidecar, daemon=True).start()

        cmd = ["pgbackrest", "backup", "--stanza=hams_prod", "--type=full"]
        config = {"storage_type": "local"}
        return_code, output = backup_worker._run_pgbackrest_via_sidecar(cmd, config, 99)

        self.assertEqual(return_code, 0)
        self.assertIn("backup complete", output)
        # Both the request and result files are cleaned up once consumed --
        # the request carried no secret here, but the convention holds either way.
        self.assertFalse(os.path.exists(os.path.join(self._tmpdir, "request-99.json")))
        self.assertFalse(os.path.exists(os.path.join(self._tmpdir, "result-99.json")))

    def test_an_unreadable_result_file_fails_the_job_instead_of_raising(self):
        # Tests [@ANCHOR: backup_management:COMM_pgbackrest_privileged_sidecar]
        def fake_sidecar():
            self._wait_for_file(os.path.join(self._tmpdir, "request-98.json"))
            with open(os.path.join(self._tmpdir, "result-98.json"), "w") as f:
                f.write('{"return_code": 0, "outp')

        threading.Thread(target=fake_sidecar, daemon=True).start()
        return_code, output = backup_worker._run_pgbackrest_via_sidecar(
            ["pgbackrest", "backup", "--stanza=hams_prod", "--type=full"], {"storage_type": "local"}, 98
        )
        self.assertEqual(return_code, 1)
        self.assertIn("unreadable", output)
        self.assertFalse(os.path.exists(os.path.join(self._tmpdir, "result-98.json")))

    def test_request_file_carries_s3_secrets_but_not_in_argv(self):
        captured = {}

        def fake_sidecar():
            request_path = os.path.join(self._tmpdir, "request-100.json")
            self._wait_for_file(request_path)
            with open(request_path) as f:
                captured.update(json.load(f))
            self._write_result(100, 0, "ok")

        threading.Thread(target=fake_sidecar, daemon=True).start()

        cmd = ["pgbackrest", "backup", "--stanza=hams_prod", "--repo1-type=s3"]
        config = {
            "storage_type": "s3",
            "access_key": "AKIAFAKE",
            "secret_key": "sekrit",
        }
        backup_worker._run_pgbackrest_via_sidecar(cmd, config, 100)

        self.assertEqual(captured["cmd"], cmd)
        self.assertNotIn("AKIAFAKE", cmd)  # never in argv
        self.assertEqual(captured["env"]["PGBACKREST_REPO1_S3_KEY"], "AKIAFAKE")
        self.assertEqual(captured["env"]["PGBACKREST_REPO1_S3_KEY_SECRET"], "sekrit")

    def test_host_defined_repository_gets_no_repo1_key_in_the_request(self):
        # pgbackrest_repo=2 means the repository lives in pgbackrest.conf with its own key; a
        # forwarded PGBACKREST_REPO1_S3_KEY would make pgBackRest reject --repo=2.
        captured = {}

        def fake_sidecar():
            request_path = os.path.join(self._tmpdir, "request-102.json")
            self._wait_for_file(request_path)
            with open(request_path) as f:
                captured.update(json.load(f))
            self._write_result(102, 0, "ok")

        threading.Thread(target=fake_sidecar, daemon=True).start()
        cmd = ["pgbackrest", "info", "--stanza=hams_prod", "--repo=2"]
        config = {"storage_type": "b2", "access_key": "AKIAFAKE", "secret_key": "sekrit", "pgbackrest_repo": 2}
        backup_worker._run_pgbackrest_via_sidecar(cmd, config, 102)
        self.assertEqual(captured["env"], {})

    def test_invalid_stanza_raises_before_touching_the_filesystem(self):
        cmd = ["pgbackrest", "backup", "--stanza=../../etc/passwd"]
        with self.assertRaises(ValueError):
            backup_worker._run_pgbackrest_via_sidecar(cmd, {}, 101)
        self.assertEqual(os.listdir(self._tmpdir), [])

    def test_a_stanza_with_a_trailing_newline_is_refused(self):
        cmd = ["pgbackrest", "backup", "--stanza=hams_prod\n"]
        with self.assertRaises(ValueError):
            backup_worker._run_pgbackrest_via_sidecar(cmd, {}, 103)
        self.assertEqual(os.listdir(self._tmpdir), [])

    def test_timeout_cleans_up_the_request_and_reports_failure(self):
        cmd = ["pgbackrest", "backup", "--stanza=hams_prod"]
        return_code, output = backup_worker._run_pgbackrest_via_sidecar(cmd, {}, 102)
        self.assertEqual(return_code, 1)
        self.assertIn("Timed out", output)
        self.assertEqual(os.listdir(self._tmpdir), [])

    def test_a_real_channel_is_serviced_during_the_wait_not_just_slept_through(self):
        # Tests [@ANCHOR: backup_management:COMM_pgbackrest_privileged_sidecar]
        # A bare time.sleep() here never lets pika process heartbeats during a
        # multi-minute wait, so RabbitMQ resets the connection and the worker
        # reprocesses an already-succeeded job forever (see this function's own
        # docstring). This proves that, when a real
        # channel is passed, the wait goes through channel.connection.
        # process_data_events() instead of a bare sleep.
        def fake_sidecar():
            self._wait_for_file(os.path.join(self._tmpdir, "request-103.json"))
            time.sleep(0.03)  # force at least one real poll iteration
            self._write_result(103, 0, "backup complete")

        threading.Thread(target=fake_sidecar, daemon=True).start()

        mock_channel = MagicMock()
        cmd = ["pgbackrest", "backup", "--stanza=hams_prod"]
        return_code, output = backup_worker._run_pgbackrest_via_sidecar(
            cmd, {}, 103, channel=mock_channel
        )

        self.assertEqual(return_code, 0)
        self.assertIn("backup complete", output)
        self.assertTrue(mock_channel.connection.process_data_events.called)
        # Never a bare sleep when a real channel is available -- the heartbeat
        # would starve again if this regressed back to time.sleep().
        for call in mock_channel.connection.process_data_events.call_args_list:
            self.assertEqual(call.kwargs.get("time_limit"), backup_worker.PGBACKREST_SIDECAR_POLL_INTERVAL)

    @patch("main.time.sleep")
    def test_no_channel_falls_back_to_a_plain_sleep_not_a_crash(self, mock_sleep):
        # The earlier tests above all call with no channel (the default) and
        # already prove that path works end to end -- this test makes the
        # fallback itself explicit and pins it against a future regression
        # that silently makes channel required.
        cmd = ["pgbackrest", "backup", "--stanza=hams_prod"]
        return_code, output = backup_worker._run_pgbackrest_via_sidecar(cmd, {}, 104)
        self.assertEqual(return_code, 1)  # no result file ever written -- times out
        self.assertIn("Timed out", output)
        mock_sleep.assert_called_with(backup_worker.PGBACKREST_SIDECAR_POLL_INTERVAL)


# [@ANCHOR: backup_management:COMM_test_ensure_kopia_s3_repository]
class TestEnsureKopiaS3Repository(unittest.TestCase):
    # Tests [@ANCHOR: backup_management:COMM_ensure_kopia_s3_repository]
    #
    # Mocks subprocess.run rather than invoking a real kopia binary/bucket
    # (no real S3/B2 credentials exist in this environment), but the
    # connect-fails-then-create / create-fails-when-already-connected
    # contract these mocks encode was verified directly against a real,
    # locally installed kopia 0.23.1 binary (filesystem backend) before
    # writing this code -- see _ensure_kopia_s3_repository's own docstring.

    def setUp(self):
        self.config = {
            "storage_type": "s3",
            "bucket_name": "my-bucket",
            "endpoint_url": "https://s3.us-west-002.backblazeb2.com",
        }
        self.env_vars = {"AWS_ACCESS_KEY_ID": "ak", "AWS_SECRET_ACCESS_KEY": "sk"}
        self.config_file = "/var/lib/odoo/backups/.kopia-configs/config_42.config"  # the daemon's real config dir; makedirs and the kopia call are mocked

    @patch("main.os.makedirs")
    @patch("main.subprocess.run")
    def test_00_connect_and_create_both_have_a_timeout(self, mock_run, mock_makedirs):
        mock_run.return_value = MagicMock(returncode=1, stdout="", stderr="x")
        with self.assertRaises(ValueError):
            backup_worker._ensure_kopia_s3_repository(self.config, self.env_vars, self.config_file)
        self.assertEqual(mock_run.call_count, 2)
        for call in mock_run.call_args_list:
            self.assertEqual(call.kwargs.get("timeout"), backup_worker.KOPIA_REPOSITORY_TIMEOUT_SECONDS)

    @patch("main.os.makedirs")
    @patch("main.subprocess.run")
    def test_01_already_connected_no_create_attempted(self, mock_run, mock_makedirs):
        mock_run.return_value = MagicMock(returncode=0, stdout="", stderr="")
        backup_worker._ensure_kopia_s3_repository(
            self.config, self.env_vars, self.config_file
        )
        self.assertEqual(mock_run.call_count, 1)
        connect_cmd = mock_run.call_args_list[0].args[0]
        self.assertEqual(
            connect_cmd,
            [
                "kopia",
                "repository",
                "connect",
                "s3",
                "--bucket",
                "my-bucket",
                "--endpoint",
                "s3.us-west-002.backblazeb2.com",
            ],
        )
        self.assertEqual(mock_run.call_args_list[0].kwargs["env"], self.env_vars)

    @patch("main.os.makedirs")
    @patch("main.subprocess.run")
    def test_02_first_run_connect_fails_then_create_succeeds(
        self, mock_run, mock_makedirs
    ):
        mock_run.side_effect = [
            MagicMock(
                returncode=1,
                stdout="",
                stderr="error connecting to repository: repository not "
                "initialized in the provided storage",
            ),
            MagicMock(returncode=0, stdout="", stderr=""),
        ]
        backup_worker._ensure_kopia_s3_repository(
            self.config, self.env_vars, self.config_file
        )
        self.assertEqual(mock_run.call_count, 2)
        connect_cmd = mock_run.call_args_list[0].args[0]
        create_cmd = mock_run.call_args_list[1].args[0]
        self.assertEqual(connect_cmd[:4], ["kopia", "repository", "connect", "s3"])
        self.assertEqual(create_cmd[:4], ["kopia", "repository", "create", "s3"])
        self.assertEqual(create_cmd[4:], connect_cmd[4:])

    @patch("main.os.makedirs")
    @patch("main.subprocess.run")
    def test_03_both_connect_and_create_fail_raises_value_error(
        self, mock_run, mock_makedirs
    ):
        mock_run.side_effect = [
            MagicMock(returncode=1, stdout="", stderr="connect: access denied"),
            MagicMock(returncode=1, stdout="", stderr="create: access denied"),
        ]
        with self.assertRaises(ValueError):
            backup_worker._ensure_kopia_s3_repository(
                self.config, self.env_vars, self.config_file
            )

    @patch("main.os.makedirs")
    @patch("main.subprocess.run")
    def test_05_credentials_in_kopia_stderr_do_not_reach_the_error(self, mock_run, mock_makedirs):
        # Tests [@ANCHOR: backup_management:redact_secrets]
        # [@ANCHOR: backup_management:test_05_credentials_in_kopia_stderr_do_not_reach_the_error]
        env = {"AWS_ACCESS_KEY_ID": "K0012345abcde", "AWS_SECRET_ACCESS_KEY": "s3cr3tvalueXYZ", "KOPIA_PASSWORD": "hunter2pw"}
        mock_run.side_effect = [
            MagicMock(returncode=1, stdout="", stderr="dial https://K0012345abcde:s3cr3tvalueXYZ@host/b: refused; password=hunter2pw"),
            MagicMock(returncode=1, stdout="", stderr="access_key: AKIAABCDEFGHIJKLMNOP secret-access-key=zzzz1234 token: tok_9876"),
        ]
        with self.assertRaises(ValueError) as caught, self.assertLogs("main", level="INFO") as logs:
            backup_worker._ensure_kopia_s3_repository(self.config, env, self.config_file)
        shown = str(caught.exception) + "\n".join(logs.output)
        for secret in ("K0012345abcde", "s3cr3tvalueXYZ", "hunter2pw", "AKIAABCDEFGHIJKLMNOP", "zzzz1234", "tok_9876"):
            self.assertNotIn(secret, shown)
        self.assertIn("refused", shown)

    @patch("main.os.makedirs")
    @patch("main.subprocess.run")
    def test_04_http_endpoint_adds_disable_tls(self, mock_run, mock_makedirs):
        mock_run.return_value = MagicMock(returncode=0, stdout="", stderr="")
        http_config = dict(self.config, endpoint_url="http://minio.local:9000")
        backup_worker._ensure_kopia_s3_repository(
            http_config, self.env_vars, self.config_file
        )
        connect_cmd = mock_run.call_args_list[0].args[0]
        self.assertIn("--disable-tls", connect_cmd)
        self.assertIn("minio.local:9000", connect_cmd)


# [@ANCHOR: backup_management:COMM_test_redact_payload]
class TestRedactPayload(unittest.TestCase):
    # Tests [@ANCHOR: backup_management:COMM_redact_payload]
    # Tests [@ANCHOR: backup_management_restore_wizard_backup_restore_wizard]
    def test_01_every_secret_key_is_masked_and_the_rest_is_kept(self):
        payload = {
            "job_id": 7,
            "engine": "kopia",
            "kopia_password": "hunter2",
            "secret_key": "s3-secret",
            "access_key": "s3-access",
            "bucket_name": "b",
        }
        redacted = backup_worker._redact_payload(payload)
        for key in ("kopia_password", "secret_key", "access_key"):
            self.assertEqual(redacted[key], "***REDACTED***")
        self.assertEqual(redacted["job_id"], 7)
        self.assertEqual(redacted["bucket_name"], "b")
        # The original is not changed: execute_job still needs the real credentials.
        self.assertEqual(payload["secret_key"], "s3-secret")

    def test_02_an_empty_secret_stays_empty_so_a_log_reader_can_tell_it_was_not_set(self):
        redacted = backup_worker._redact_payload({"secret_key": "", "access_key": None})
        self.assertEqual(redacted, {"secret_key": "", "access_key": None})

    def test_03_a_payload_that_is_not_a_dict_comes_back_unchanged(self):
        self.assertEqual(backup_worker._redact_payload("not a dict"), "not a dict")
        self.assertIsNone(backup_worker._redact_payload(None))


# [@ANCHOR: backup_management:COMM_test_execute_job_s3_b2]
class TestExecuteJobS3B2CommandBuilding(unittest.TestCase):
    # Tests [@ANCHOR: backup_management:COMM_test_backup_worker_real]
    #
    # execute_job's own real, end-to-end behavior against a live RabbitMQ +
    # daemon process is covered by
    # backup_management/tests/test_backup_worker_real.py
    # (RealTransactionCase, no real S3/B2 credentials required there
    # either -- it exercises the "dummy"/unrecognized-engine path). These
    # tests mirror this file's own existing convention instead
    # (unittest.mock over a real subprocess), asserting on the exact argv
    # and env dict execute_job hands to subprocess.Popen/subprocess.run
    # for the new S3/B2 code paths specifically.

    def _make_ch_method(self):
        ch = MagicMock()
        method = MagicMock()
        method.delivery_tag = "tag-1"
        return ch, method

    def _popen_result(self, stdout_text=""):
        proc = MagicMock()
        # execute_job reads stdout in a loop until read() returns falsy.
        proc.stdout.read.side_effect = [stdout_text, ""]
        proc.wait.return_value = 0
        return proc

    # Tests [@ANCHOR: backup_management_sql_views_backup_latest_snapshot_view]
    # Tests [@ANCHOR: backup_management_backup_snapshot_backup_snapshot]
    # Tests [@ANCHOR: backup_management_backup_job_backup_job]
    @patch("main._json2_call")
    @patch("main.subprocess.Popen")
    @patch("main.subprocess.run")
    @patch("main.shutil.which", return_value="/usr/bin/kopia")
    @patch("main.os.makedirs")
    def test_01_kopia_s3_job_connects_before_snapshot_and_hides_secrets(
        self, mock_makedirs, mock_which, mock_run, mock_popen, mock_json2
    ):
        mock_run.return_value = MagicMock(returncode=0, stdout="", stderr="")
        mock_popen.return_value = self._popen_result()
        ch, method = self._make_ch_method()
        payload = {
            "job_id": 1,
            "engine": "kopia",
            "target_path": "/var/lib/odoo/backups/site1",
            "config_id": 42,
            "storage_type": "s3",
            "bucket_name": "hams-backups",
            "endpoint_url": "https://s3.amazonaws.com",
            "access_key": "AKIAFAKEKEY",
            "secret_key": "fakesecretvalue",
        }
        body = backup_worker.json.dumps(payload)
        backup_worker.execute_job(ch, method, MagicMock(), body)

        # The pre-step: kopia repository connect ran before the snapshot cmd.
        connect_cmd = mock_run.call_args_list[0].args[0]
        self.assertEqual(connect_cmd[:4], ["kopia", "repository", "connect", "s3"])
        self.assertIn("hams-backups", connect_cmd)

        # The main snapshot command itself is unchanged -- no S3 flags belong
        # on it; the repository is already selected via KOPIA_CONFIG_PATH.
        snapshot_cmd = mock_popen.call_args.args[0]
        self.assertEqual(
            snapshot_cmd,
            [
                "kopia",
                "snapshot",
                "create",
                "--json",
                "--",
                "/var/lib/odoo/backups/site1",
            ],
        )

        popen_env = mock_popen.call_args.kwargs["env"]
        self.assertEqual(popen_env["AWS_ACCESS_KEY_ID"], "AKIAFAKEKEY")
        self.assertEqual(popen_env["AWS_SECRET_ACCESS_KEY"], "fakesecretvalue")
        # Tests [@ANCHOR: backup_management:kopia_config_file]
        self.assertEqual(
            popen_env["KOPIA_CONFIG_PATH"],
            backup_worker._kopia_config_file(42),
        )

        run_env = mock_run.call_args_list[0].kwargs["env"]
        self.assertEqual(run_env["AWS_ACCESS_KEY_ID"], "AKIAFAKEKEY")

    # test_02 and test_03 used to assert directly on subprocess.Popen's own call
    # args, matching every other test in this class -- but a real pgbackrest
    # "backup" can no longer run as this daemon's own `odoo` account at all
    # (NoNewPrivileges=true blocks it; see main.py's own
    # _run_pgbackrest_via_sidecar() docstring), so execute_job now delegates the
    # whole operation there instead of calling subprocess.Popen directly. These
    # two now assert on *that* call's args; TestRunPgbackrestViaSidecar below
    # covers the delegation function's own real filesystem protocol end to end.
    @patch("main._json2_call")
    @patch("main._run_pgbackrest_via_sidecar")
    def test_02_pgbackrest_s3_backup_job_delegates_to_the_privileged_sidecar(
        self, mock_sidecar, mock_json2
    ):
        mock_sidecar.return_value = (0, "backup complete")
        ch, method = self._make_ch_method()
        payload = {
            "job_id": 2,
            "engine": "pgbackrest",
            "target_path": "mystanza",
            "config_id": 7,
            "storage_type": "b2",
            "bucket_name": "b2-bucket",
            "endpoint_url": "https://s3.us-west-002.backblazeb2.com",
            "access_key": "b2keyid",
            "secret_key": "b2applicationkey",
            "keep_daily": 5,
        }
        body = backup_worker.json.dumps(payload)
        backup_worker.execute_job(ch, method, MagicMock(), body)

        cmd, config, job_id = mock_sidecar.call_args.args
        self.assertEqual(cmd[0], "pgbackrest")
        self.assertEqual(cmd[1], "backup")
        self.assertIn("--repo1-type=s3", cmd)
        self.assertIn("--repo1-s3-bucket=b2-bucket", cmd)
        self.assertIn(
            "--repo1-s3-endpoint=s3.us-west-002.backblazeb2.com", cmd
        )
        self.assertIn("--repo1-retention-full=5", cmd)
        # Never the raw secret values in argv -- pgbackrest's real CLI refuses
        # them there outright; they travel via `config`, read by the sidecar
        # delegation function itself, same as the direct-Popen path used to.
        joined = " ".join(cmd)
        self.assertNotIn("b2keyid", joined)
        self.assertNotIn("b2applicationkey", joined)
        self.assertEqual(job_id, 2)
        self.assertEqual(config["access_key"], "b2keyid")
        self.assertEqual(config["secret_key"], "b2applicationkey")
        # The real channel must reach the sidecar call -- see this function's
        # own docstring: without it, the polling wait falls back to a
        # bare time.sleep() that starves the RabbitMQ heartbeat during a
        # real, multi-minute backup.
        self.assertIs(mock_sidecar.call_args.kwargs.get("channel"), ch)

    @patch("main._json2_call")
    @patch("main._run_pgbackrest_via_sidecar")
    def test_02b_sidecar_output_is_logged_exactly_once(self, mock_sidecar, mock_json2):
        # The sidecar branch must not send sidecar_output via an early
        # append_log call, because the shared "write final state" block
        # below unconditionally appends it to unsent_buffer and sends it
        # again -- every sidecar backup's own output would land in the job
        # log twice. A bare, call-count-blind mock (the shape every other
        # test in this class uses) cannot catch this; this test exists
        # specifically to.
        mock_sidecar.return_value = (0, "backup complete: full backup size = 1.2GB")
        ch, method = self._make_ch_method()
        payload = {
            "job_id": 20,
            "engine": "pgbackrest",
            "target_path": "mystanza",
            "config_id": 7,
            "storage_type": "local",
        }
        body = backup_worker.json.dumps(payload)
        backup_worker.execute_job(ch, method, MagicMock(), body)

        append_log_calls = [
            c for c in mock_json2.call_args_list if c.args[:2] == ("backup.job", "append_log")
        ]
        self.assertEqual(
            len(append_log_calls),
            1,
            f"expected exactly one append_log call, got {len(append_log_calls)}: {append_log_calls}",
        )
        self.assertEqual(
            append_log_calls[0].kwargs["text_chunk"].count("backup complete"),
            1,
        )

    @patch("main._json2_call")
    @patch("main._run_pgbackrest_via_sidecar")
    def test_03_local_storage_type_unaffected(self, mock_sidecar, mock_json2):
        # Regression guard: a plain local-storage pgbackrest job must not
        # gain any --repo1-s3-* flags, and still routes through the sidecar
        # (local storage changes the repo target, not the privilege problem --
        # this account still can't read PostgreSQL's own data directory).
        mock_sidecar.return_value = (0, "")
        ch, method = self._make_ch_method()
        payload = {
            "job_id": 3,
            "engine": "pgbackrest",
            "target_path": "localstanza",
            "config_id": 9,
            "storage_type": "local",
        }
        body = backup_worker.json.dumps(payload)
        backup_worker.execute_job(ch, method, MagicMock(), body)

        cmd, config, job_id = mock_sidecar.call_args.args
        self.assertTrue(all(not c.startswith("--repo1-s3") for c in cmd))
        self.assertNotIn("access_key", config)
        self.assertEqual(job_id, 3)


class TestLogUpdateFailureDuringARunningCommand(unittest.TestCase):
    # Tests [@ANCHOR: backup_management:COMM_test_backup_worker_real]

    @patch("main.time")
    @patch("main._json2_call")
    @patch("main.subprocess.Popen")
    @patch("main.shutil.which", return_value="/usr/bin/kopia")
    def test_a_failed_throttled_log_update_does_not_abandon_the_running_command(
        self, mock_which, mock_popen, mock_json2, mock_time
    ):
        # _json2_call turns every connection failure and 5xx into OdooUnavailableError, never URLError, so a log update
        # that failed while Odoo restarted escaped the read loop: the still-running snapshot was never waited for, and the
        # job was requeued and run a second time on top of it.
        ticks = iter(range(0, 1000, 3))
        mock_time.time.side_effect = lambda: next(ticks)
        proc = MagicMock()
        proc.stdout.read.side_effect = ["first output\n", "second output\n", ""]
        proc.wait.return_value = 0
        mock_popen.return_value = proc

        def json2(model, method, **kwargs):
            if method == "append_log" and "first output" in kwargs["text_chunk"] and not json2.failed:
                json2.failed = True
                raise backup_worker.OdooUnavailableError("JSON-2 API HTTP Error 502")
            return True

        json2.failed = False
        mock_json2.side_effect = json2
        ch = MagicMock()
        method = MagicMock()
        method.delivery_tag = "tag-9"
        body = backup_worker.json.dumps(
            {"job_id": 9, "engine": "kopia", "target_path": "/var/lib/odoo/backups/site1", "config_id": 4, "storage_type": "local"}
        )
        backup_worker.execute_job(ch, method, MagicMock(), body)

        proc.wait.assert_called_once()
        ch.basic_nack.assert_not_called()
        ch.basic_ack.assert_called_once()
        states = [c.kwargs["state"] for c in mock_json2.call_args_list if c.args[:2] == ("backup.job", "report_state")]
        self.assertEqual(states[-1], "done")
        self.assertFalse([c for c in mock_json2.call_args_list if c.args[1] == "write"])
        sent = "".join(c.kwargs["text_chunk"] for c in mock_json2.call_args_list if c.args[:2] == ("backup.job", "append_log"))
        self.assertIn("second output", sent)


class TestErrorAfterTheResultIsReported(unittest.TestCase):
    """Once the job is reported done, a later failure (final log send, snapshot sync) must not turn it into a failure report
    or a requeue that runs the finished backup again."""

    def _run(self, failing_method, error):
        calls = []

        def json2(model, method, **kwargs):
            calls.append((model, method, kwargs))
            if method == failing_method:
                raise error
            return True

        proc = MagicMock()
        proc.stdout.read.side_effect = ["output\n", ""]
        proc.wait.return_value = 0
        ch, method = MagicMock(), MagicMock()
        method.delivery_tag = "tag-d"
        body = backup_worker.json.dumps(
            {"job_id": 9, "engine": "kopia", "target_path": "/var/lib/odoo/backups/site1", "config_id": 4, "storage_type": "local"}
        )
        with patch("main._json2_call", side_effect=json2), patch("main.subprocess.Popen", return_value=proc), patch(
            "main.shutil.which", return_value="/usr/bin/kopia"
        ), patch("main.time.sleep"):
            backup_worker.execute_job(ch, method, MagicMock(), body)
        return ch, calls

    def test_an_error_after_done_is_logged_not_reported_or_requeued(self):
        # Tests [@ANCHOR: backup_management:COMM_test_backup_worker_real]
        for failing in ("append_log", "action_sync_snapshots"):
            for error in (backup_worker.OdooUnavailableError("JSON-2 API HTTP Error 502"), backup_worker.OdooAPIError("boom")):
                with self.subTest(failing=failing, error=type(error).__name__):
                    ch, calls = self._run(failing, error)
                    ch.basic_nack.assert_not_called()
                    ch.basic_ack.assert_called_once()
                    self.assertFalse([c for c in calls if c[1] == "report_backup_failure"])
                    states = [c[2]["state"] for c in calls if c[1] == "report_state"]
                    self.assertEqual(states, ["processing", "done"])


class TestOutputBuffersAreCapped(unittest.TestCase):
    def test_append_capped_keeps_the_head_and_adds_one_note(self):
        # Tests [@ANCHOR: backup_management:append_capped]
        # [@ANCHOR: backup_management:test_append_capped_keeps_the_head_and_adds_one_note]
        with patch.object(backup_worker, "LOG_BUFFER_MAX_CHARS", 10):
            buf = backup_worker._append_capped("", "abcdef")
            buf = backup_worker._append_capped(buf, "ghijklmn")
            again = backup_worker._append_capped(buf, "more")
        self.assertEqual(buf, "abcdefghij" + backup_worker.LOG_BUFFER_LIMIT_NOTE)
        self.assertEqual(again, buf)

    def test_a_runaway_command_does_not_fill_the_buffers_and_the_failure_keeps_its_tail(self):
        # Tests [@ANCHOR: backup_management:COMM_test_backup_worker_real]
        sent, calls = [], []

        def json2(model, method, **kwargs):
            calls.append((model, method, kwargs))
            if method == "append_log":
                sent.append(kwargs["text_chunk"])
            return True

        proc = MagicMock()
        proc.stdout.read.side_effect = ["x" * 1000] * 50 + ["THE REAL ERROR\n", ""]
        proc.wait.return_value = 1
        ch, method = MagicMock(), MagicMock()
        method.delivery_tag = "tag-c"
        body = backup_worker.json.dumps(
            {"job_id": 9, "engine": "kopia", "target_path": "/var/lib/odoo/backups/site1", "config_id": 4, "storage_type": "local"}
        )
        with patch.object(backup_worker, "LOG_BUFFER_MAX_CHARS", 2000), patch("main._json2_call", side_effect=json2), patch(
            "main.subprocess.Popen", return_value=proc
        ), patch("main.shutil.which", return_value="/usr/bin/kopia"), patch("main.time.time", return_value=0):
            backup_worker.execute_job(ch, method, MagicMock(), body)
        self.assertLess(len("".join(sent)), 2500)
        failure = [c[2]["message"] for c in calls if c[1] == "report_backup_failure"]
        self.assertIn("THE REAL ERROR", failure[0])


class TestUnexpectedExceptionIsolation(unittest.TestCase):
    """An exception outside execute_job's expected types fails that one job."""

    def _ch_method(self):
        ch = MagicMock()
        method = MagicMock()
        method.delivery_tag = "tag-x"
        return ch, method

    def _s3_body(self):
        return backup_worker.json.dumps(
            {
                "job_id": 41,
                "engine": "pgbackrest",
                "target_path": "stanza",
                "config_id": 7,
                "storage_type": "s3",
            }
        )

    @patch("main._json2_call")
    @patch("main._pgbackrest_s3_repo_args", side_effect=KeyError("bucket"))
    @patch("main.shutil.which", return_value="/usr/bin/pgbackrest")
    def test_01_unexpected_exception_fails_job_and_is_reported(
        self, mock_which, mock_args, mock_json2
    ):
        ch, method = self._ch_method()
        with self.assertLogs(backup_worker.logger, level="ERROR") as logs:
            backup_worker.execute_job(ch, method, MagicMock(), self._s3_body())
        # Daemon survives: the message is acked exactly once.
        ch.basic_ack.assert_called_once_with(delivery_tag="tag-x")
        # Logged with job context and the exception type.
        self.assertTrue(any("job 41" in m and "KeyError" in m for m in logs.output))
        # Recorded on the job and reported on the config.
        calls = mock_json2.call_args_list
        self.assertTrue(
            any(
                c.args[:2] == ("backup.job", "report_state")
                and c.kwargs.get("state") == "failed"
                for c in calls
            )
        )
        self.assertTrue(
            any(
                c.args[:2] == ("backup.config", "report_backup_failure")
                and "KeyError" in c.kwargs.get("message", "")
                for c in calls
            )
        )

    @patch("main._json2_call")
    def test_02_non_object_json_body_does_not_kill_worker(self, mock_json2):
        ch, method = self._ch_method()
        # Valid JSON that is not an object: payload.get raises AttributeError.
        backup_worker.execute_job(ch, method, MagicMock(), "[1, 2, 3]")
        ch.basic_ack.assert_called_once_with(delivery_tag="tag-x")

    @patch("main._json2_call", side_effect=KeyError("reporting broke"))
    @patch("main._pgbackrest_s3_repo_args", side_effect=KeyError("bucket"))
    @patch("main.shutil.which", return_value="/usr/bin/pgbackrest")
    def test_03_failure_while_reporting_does_not_kill_worker(
        self, mock_which, mock_args, mock_json2
    ):
        ch, method = self._ch_method()
        backup_worker.execute_job(ch, method, MagicMock(), self._s3_body())
        ch.basic_ack.assert_called_once_with(delivery_tag="tag-x")

    @patch("main._json2_call")
    @patch("main._pgbackrest_s3_repo_args", side_effect=MemoryError())
    @patch("main.shutil.which", return_value="/usr/bin/pgbackrest")
    def test_04_memory_error_still_fails_fast(
        self, mock_which, mock_args, mock_json2
    ):
        ch, method = self._ch_method()
        with self.assertRaises(MemoryError):
            backup_worker.execute_job(ch, method, MagicMock(), self._s3_body())
        ch.basic_ack.assert_not_called()


class TestPgbackrestBackupTypeAndRetention(unittest.TestCase):
    # Tests [@ANCHOR: backup_management:COMM_test_execute_job_s3_b2]
    # The exact command line for each schedule and retention setting.

    def _cmd(self, **extra):
        payload = {"job_id": 6, "engine": "pgbackrest", "config_engine": "pgbackrest", "target_path": "hams_prod",
                   "config_id": 3, "storage_type": "local", "keep_daily": 30, "pgbackrest_repo": 2}
        payload.update(extra)
        with patch("main._json2_call"), patch("main._run_pgbackrest_via_sidecar") as sidecar:
            sidecar.return_value = (0, "ok")
            backup_worker.execute_job(MagicMock(), MagicMock(), MagicMock(), backup_worker.json.dumps(payload))
        cmd = sidecar.call_args.args[0]
        pgbackrest_sidecar._validate_request_cmd(cmd)
        return cmd

    def _expected(self, backup_type, repo, *retention):
        return ["pgbackrest", "backup", "--stanza=hams_prod", f"--type={backup_type}", f"--repo={repo}", *retention]

    def test_default_payload_is_a_full_with_count_retention(self):
        self.assertEqual(self._cmd(), self._expected("full", 2, "--repo2-retention-full=30"))

    def test_repo2_incremental_keeps_30_days(self):
        self.assertEqual(
            self._cmd(backup_type="incr", retention_by_days=True),
            self._expected("incr", 2, "--repo2-retention-full=30", "--repo2-retention-full-type=time"),
        )

    def test_repo3_full_keeps_14_days(self):
        self.assertEqual(
            self._cmd(backup_type="full", retention_by_days=True, pgbackrest_repo=3, keep_daily=14),
            self._expected("full", 3, "--repo3-retention-full=14", "--repo3-retention-full-type=time"),
        )

    def test_repo3_incremental_keeps_14_days(self):
        self.assertEqual(
            self._cmd(backup_type="incr", retention_by_days=True, pgbackrest_repo=3, keep_daily=14),
            self._expected("incr", 3, "--repo3-retention-full=14", "--repo3-retention-full-type=time"),
        )

    def test_no_retention_arguments_when_keep_daily_is_zero(self):
        self.assertEqual(self._cmd(retention_by_days=True, keep_daily=0), self._expected("full", 2))

    def test_an_unknown_backup_type_is_a_full(self):
        self.assertEqual(self._cmd(backup_type="incr; id", keep_daily=0), self._expected("full", 2))

    def test_legacy_repo1_with_time_retention(self):
        cmd = self._cmd(backup_type="incr", retention_by_days=True, pgbackrest_repo=0, storage_type="b2",
                        bucket_name="b", endpoint_url="s3.example.com")
        self.assertEqual(cmd, [
            "pgbackrest", "backup", "--stanza=hams_prod", "--type=incr", "--repo1-type=s3", "--repo1-s3-bucket=b",
            "--repo1-s3-endpoint=s3.example.com", "--repo1-s3-region=us-east-1", "--repo1-path=/hams_prod",
            "--repo1-retention-full=30", "--repo1-retention-full-type=time",
        ])


class TestPgbackrestRepoNumber(unittest.TestCase):
    # Tests the encrypted-repository selection (config "pgbackrest_repo"): the repository is
    # defined only in pgbackrest.conf on the host, so the daemon passes --repo=N and no storage
    # flags; pgBackRest requires --repo for backup once two repositories are configured.

    def test_number_defaults_to_zero(self):
        # Tests [@ANCHOR: backup_management:_pgbackrest_repo_number]
        self.assertEqual(backup_worker._pgbackrest_repo_number({}), 0)
        self.assertEqual(backup_worker._pgbackrest_repo_number({"pgbackrest_repo": 0}), 0)
        self.assertEqual(backup_worker._pgbackrest_repo_number({"pgbackrest_repo": None}), 0)

    def test_number_accepts_a_valid_repo(self):
        # Tests [@ANCHOR: backup_management:_pgbackrest_repo_number]
        self.assertEqual(backup_worker._pgbackrest_repo_number({"pgbackrest_repo": 2}), 2)

    def test_number_rejects_garbage(self):
        # Tests [@ANCHOR: backup_management:_pgbackrest_repo_number]
        for bad in ("x; rm", -1, 257, [2], True, 2.5, "2.5"):
            with self.assertRaises(ValueError):
                backup_worker._pgbackrest_repo_number({"pgbackrest_repo": bad})

    def _run(self, payload):
        ch = MagicMock()
        method = MagicMock()
        method.delivery_tag = "t"
        with patch("main._json2_call"), patch("main._run_pgbackrest_via_sidecar") as sidecar:
            sidecar.return_value = (0, "ok")
            backup_worker.execute_job(ch, method, MagicMock(), backup_worker.json.dumps(payload))
        return sidecar.call_args.args[0]

    def _payload(self, engine, **extra):
        payload = {
            "job_id": 5, "engine": engine, "config_engine": "pgbackrest", "target_path": "hams_prod",
            "config_id": 2, "storage_type": "b2", "bucket_name": "b", "endpoint_url": "s3.example.com",
            "access_key": "kid", "secret_key": "ksecret", "keep_daily": 30, "pgbackrest_repo": 2,
        }
        payload.update(extra)
        return payload

    def test_backup_selects_the_repo_and_sends_no_storage_flags(self):
        cmd = self._run(self._payload("pgbackrest"))
        self.assertEqual(cmd[:2], ["pgbackrest", "backup"])
        self.assertIn("--repo=2", cmd)
        self.assertIn("--repo2-retention-full=30", cmd)
        self.assertFalse([a for a in cmd if a.startswith("--repo1-")], cmd)
        self.assertNotIn("ksecret", " ".join(cmd))

    def test_info_selects_the_repo(self):
        cmd = self._run(self._payload("sync_snapshots"))
        self.assertEqual(cmd[:2], ["pgbackrest", "info"])
        self.assertIn("--repo=2", cmd)
        self.assertIn("--output=json", cmd)
        self.assertFalse([a for a in cmd if a.startswith("--repo1-")], cmd)

    def test_default_keeps_the_legacy_repo1_flags(self):
        cmd = self._run(self._payload("pgbackrest", pgbackrest_repo=0))
        self.assertIn("--repo1-type=s3", cmd)
        self.assertIn("--repo1-retention-full=30", cmd)
        self.assertFalse([a for a in cmd if a.startswith("--repo=")], cmd)

    def test_the_built_commands_pass_the_sidecars_own_validation(self):
        for engine in ("pgbackrest", "sync_snapshots"):
            for repo in (0, 2):
                pgbackrest_sidecar._validate_request_cmd(self._run(self._payload(engine, pgbackrest_repo=repo)))


class TestAckBeforeLongSidecarWait(unittest.TestCase):
    # RabbitMQ closes the channel of a consumer holding a delivery unacknowledged for longer than
    # consumer_timeout (30 minutes by default) and redelivers it, so a 37 to 53 minute backup was run
    # again and again. The message must be acknowledged before the wait, and only once.

    def _payload(self):
        return {"job_id": 9, "engine": "pgbackrest", "target_path": "hams_prod", "config_id": 2,
                "storage_type": "b2", "keep_daily": 30, "pgbackrest_repo": 2}

    def test_backup_is_acked_before_the_sidecar_wait_and_exactly_once(self):
        events = []
        ch = MagicMock()
        ch.basic_ack.side_effect = lambda **kw: events.append("ack")
        method = MagicMock()
        method.delivery_tag = "t"

        def fake_sidecar(cmd, config, job_id, channel=None):
            events.append("sidecar")
            return 0, "ok"

        with patch("main._json2_call"), patch("main._run_pgbackrest_via_sidecar", side_effect=fake_sidecar):
            backup_worker.execute_job(ch, method, MagicMock(), backup_worker.json.dumps(self._payload()))
        self.assertEqual(events, ["ack", "sidecar"])
        self.assertEqual(ch.basic_ack.call_count, 1)

    def test_a_failure_after_the_early_ack_does_not_ack_twice(self):
        ch = MagicMock()
        method = MagicMock()
        method.delivery_tag = "t"
        with patch("main._json2_call"), patch(
            "main._run_pgbackrest_via_sidecar", side_effect=OSError("disk full")
        ):
            backup_worker.execute_job(ch, method, MagicMock(), backup_worker.json.dumps(self._payload()))
        self.assertEqual(ch.basic_ack.call_count, 1)

    def test_a_job_that_does_not_use_the_sidecar_is_still_acked_once_at_the_end(self):
        ch = MagicMock()
        method = MagicMock()
        method.delivery_tag = "t"
        with patch("main._json2_call"), patch("main.shutil.which", return_value="/usr/bin/kopia"), patch(
            "main.subprocess.Popen"
        ) as popen:
            popen.return_value.stdout.read.side_effect = ["", ""]
            popen.return_value.wait.return_value = 0
            payload = {"job_id": 3, "engine": "sync_snapshots", "config_engine": "kopia", "config_id": 1,
                       "target_path": "x", "storage_type": "local"}
            backup_worker.execute_job(ch, method, MagicMock(), backup_worker.json.dumps(payload))
        self.assertEqual(ch.basic_ack.call_count, 1)


class TestNoNextDeliveryDuringALongSidecarWait(unittest.TestCase):
    # 2026-11-29 (ticket 116): after the early ack, prefetch 1 let the broker hand the worker the next hourly
    # sync_snapshots message while the backup callback was still waiting. pika holds it unacknowledged until the callback
    # returns, so 30 minutes later RabbitMQ closed the channel (406), the backup's result was never reported and the job
    # was marked failed 2 hours on, although the backup had finished. The consumer is cancelled before the ack, so
    # nothing is delivered during the wait.

    def test_the_consumer_is_cancelled_before_the_ack_and_the_wait(self):
        events = []
        ch = MagicMock()
        ch.basic_cancel.side_effect = lambda *a, **kw: events.append("cancel")
        ch.basic_ack.side_effect = lambda **kw: events.append("ack")
        method = MagicMock()
        method.delivery_tag = "t"
        method.consumer_tag = "ctag"

        def fake_sidecar(cmd, config, job_id, channel=None):
            events.append("sidecar")
            return 0, "ok"

        payload = {"job_id": 9, "engine": "pgbackrest", "target_path": "hams_prod", "config_id": 2,
                   "storage_type": "b2", "keep_daily": 30, "pgbackrest_repo": 2}
        with patch("main._json2_call"), patch("main._run_pgbackrest_via_sidecar", side_effect=fake_sidecar):
            backup_worker.execute_job(ch, method, MagicMock(), backup_worker.json.dumps(payload))
        self.assertEqual(events, ["cancel", "ack", "sidecar"])
        ch.basic_cancel.assert_called_once_with("ctag")

    def test_main_reconnects_and_consumes_again_after_the_consumer_was_cancelled(self):
        # start_consuming() returns once the callback cancelled the only consumer; the worker connects and consumes again.
        channel = MagicMock()
        calls = []
        channel.basic_consume.side_effect = lambda **kw: calls.append("consume")

        def start():
            calls.append("start")
            if calls.count("start") == 2:
                raise backup_worker.pika.exceptions.AMQPError("stop the loop")

        channel.start_consuming.side_effect = start
        connection = MagicMock()
        connection.channel.return_value = channel
        with patch("main.pika.BlockingConnection", return_value=connection), patch(
            "main._require_rabbitmq_credentials"
        ), patch("main.time.sleep", side_effect=SystemExit):
            with self.assertRaises(SystemExit):
                backup_worker.main()
        self.assertEqual(calls, ["consume", "start", "consume", "start"])
        # One close for the connection whose consumer was cancelled, one for the second connection that then errored.
        self.assertEqual(connection.close.call_count, 2)


class TestRunReportsFailures(unittest.TestCase):
    """run() reports an uncaught exception from main() and raises it again (never swallows it)."""

    @staticmethod
    def _real_helper():
        path = os.path.join(
            os.path.dirname(os.path.abspath(__file__)), "..", "..", "hams_helpdesk", "daemon", "exception_reporter.py"
        )
        spec = importlib.util.spec_from_file_location("exception_reporter_under_test", path)
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        return module

    def test_an_uncaught_exception_is_reported_with_the_unit_name_and_raised_again(self):
        # Tests [@ANCHOR: backup_management:worker_run]
        helper = self._real_helper()
        helper._LAST_REPORT.clear()
        sent = []
        with patch.object(backup_worker, "reporting_failures", helper.reporting_failures), patch.object(
            helper, "post_report", side_effect=lambda payload, **kw: sent.append(payload)
        ), patch.object(backup_worker, "main", side_effect=KeyError("secret k6bp@example.com")):
            with self.assertRaises(KeyError):
                backup_worker.run()
        self.assertEqual(len(sent), 1)
        self.assertEqual(sent[0]["unit"], "backup.worker.service")
        self.assertEqual(sent[0]["kind"], "consumer_exception")
        self.assertNotIn("example.com", sent[0]["journal_tail"])

    def test_a_stop_signal_is_not_reported(self):
        helper = self._real_helper()
        helper._LAST_REPORT.clear()
        with patch.object(backup_worker, "reporting_failures", helper.reporting_failures), patch.object(
            helper, "post_report"
        ) as post, patch.object(backup_worker, "main", side_effect=SystemExit(0)):
            with self.assertRaises(SystemExit):
                backup_worker.run()
        post.assert_not_called()

    def test_without_the_helper_the_daemon_still_runs_and_still_raises(self):
        # The ImportError fallback: a host that has not received exception_reporter.py yet.
        with patch.object(backup_worker, "main", side_effect=ValueError("x")):
            with self.assertRaises(ValueError):
                backup_worker.run()
        with patch.object(backup_worker, "main") as main:
            backup_worker.run()
        main.assert_called_once_with()


# [@ANCHOR: backup_management:COMM_test_prune_old_restores]
class TestPruneOldRestores(unittest.TestCase):
    # Tests [@ANCHOR: backup_management:COMM_prune_old_restores]
    def test_removes_only_old_restore_directories(self):
        base = tempfile.mkdtemp(prefix="restore_prune_test_")
        self.addCleanup(shutil.rmtree, base, True)
        old_age = time.time() - 8 * 86400
        for name in ("restore_1", "restore_2", "other_dir"):
            os.mkdir(os.path.join(base, name))
            os.makedirs(os.path.join(base, name, "sub"))
        for name in ("restore_1", "other_dir"):
            os.utime(os.path.join(base, name), (old_age, old_age))
        backup_worker._prune_old_restores(base, 7)
        self.assertEqual(sorted(os.listdir(base)), ["other_dir", "restore_2"])

    def test_a_missing_base_is_not_an_error(self):
        backup_worker._prune_old_restores("/nonexistent/restore/base", 7)


class TestSilentCommandKeepsTheConnectionAlive(unittest.TestCase):
    # Tests [@ANCHOR: backup_management:COMM_test_backup_worker_real]

    @patch("main._json2_call")
    @patch("main.subprocess.Popen")
    @patch("main.shutil.which", return_value="/usr/bin/kopia")
    def test_a_silent_command_does_not_starve_the_rabbitmq_heartbeat(self, mock_which, mock_popen, mock_json2):
        # Tests [@ANCHOR: backup_management:test_a_silent_command_does_not_starve_the_rabbitmq_heartbeat]
        # Tests [@ANCHOR: backup_management:read_stdout_chunks]
        # The read loop blocked in stdout.read() for the whole run, so pika never answered a heartbeat: after the broker's
        # window the connection was reset, the finished job could not be acknowledged and was run again.
        serviced = threading.Event()
        proc = MagicMock()

        def read(size):
            # A silent command: nothing comes until the connection has been serviced (the old loop never did).
            serviced.wait(timeout=120)  # a safety net: ends the moment the connection is serviced
            return ""

        proc.stdout.read.side_effect = read
        proc.wait.return_value = 0
        mock_popen.return_value = proc
        ch = MagicMock()
        ch.connection.process_data_events.side_effect = lambda time_limit=0: serviced.set()
        method = MagicMock()
        method.delivery_tag = "tag-7"
        body = backup_worker.json.dumps(
            {"job_id": 7, "engine": "kopia", "target_path": "/var/lib/odoo/backups/site1", "config_id": 4, "storage_type": "local"}
        )
        backup_worker.execute_job(ch, method, MagicMock(), body)

        self.assertTrue(serviced.is_set(), "the connection was never serviced while the command ran")
        ch.basic_ack.assert_called_once()


class TestMainClosesConnection(unittest.TestCase):
    # Tests [@ANCHOR: backup_management:worker_run]
    @patch("main._require_rabbitmq_credentials")
    @patch("main.time.sleep", side_effect=KeyboardInterrupt)
    @patch("main.pika.BlockingConnection")
    def test_a_connection_that_errors_is_closed_before_the_retry(self, mock_conn, _sleep, _req):
        connection = mock_conn.return_value
        connection.is_open = True
        connection.channel.return_value.start_consuming.side_effect = backup_worker.pika.exceptions.AMQPError("boom")
        with self.assertRaises(KeyboardInterrupt):  # stands in for the loop's next turn
            backup_worker.main()
        connection.close.assert_called_once()


if __name__ == "__main__":
    unittest.main()


class TestJson2CallReloadsARotatedKey(unittest.TestCase):
    """Ticket 116 (2026-10-28): every daemon key was rotated on 2026-10-27 15:34; this long-running worker kept the key it
    read at start, got "401 Invalid apikey" on every call for nine days and ran no pgbackrest backup."""

    OLD, NEW = "old-key-value", "new-key-value"

    def setUp(self):
        self.seen = []
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.env_file = os.path.join(self.tmp.name, "backup_worker.env")
        for name, value in (("ODOO_PASS", self.OLD), ("ODOO_KEY_ENV_FILE", self.env_file)):
            patcher = patch.object(backup_worker, name, value)
            patcher.start()
            self.addCleanup(patcher.stop)
        patcher = patch.object(backup_worker._OPENER, "open", side_effect=self._odoo)
        patcher.start()
        self.addCleanup(patcher.stop)

    def _odoo(self, request, timeout=None):
        """Odoo's JSON-2 endpoint: the new key is accepted, any other is refused with a 401."""
        token = request.get_header("Authorization").removeprefix("Bearer ")
        self.seen.append(token)
        if token != self.NEW:
            raise urllib.error.HTTPError(
                request.full_url, 401, "Unauthorized", {}, io.BytesIO(b'{"message": "Invalid apikey"}')
            )
        response = MagicMock()
        response.__enter__.return_value = response
        response.read.return_value = b"[1, 2]"
        return response

    def test_a_timeout_or_cut_off_while_reading_the_answer_is_odoo_unavailable(self):
        # Tests [@ANCHOR: backup_management:COMM_json2_call]
        # The throttled log update and the job's failure report catch only OdooAPIError: a raw TimeoutError out of
        # response.read() ended the output loop and left the running backup command orphaned.
        for error in (TimeoutError("read timed out"), ConnectionResetError("reset"), http.client.IncompleteRead(b"[1")):
            with self.subTest(error=type(error).__name__):
                response = MagicMock()
                response.__enter__.return_value = response
                response.read.side_effect = error
                with patch.object(backup_worker._OPENER, "open", return_value=response):
                    with self.assertRaises(backup_worker.OdooUnavailableError):
                        backup_worker._json2_call("backup.job", "get_jobs")

    def _write_key_file(self, text):
        with open(self.env_file, "w", encoding="utf-8") as handle:
            handle.write(text)

    # [@ANCHOR: backup_management:test_json2_call_reloads_a_rotated_key]
    def test_json2_call_reloads_a_rotated_key(self):
        # Tests [@ANCHOR: backup_management:reload_odoo_key]
        # Tests [@ANCHOR: backup_management:COMM_json2_call]
        self._write_key_file(f"OTHER=x\nODOO_RPC_KEY={self.NEW}\n")
        self.assertEqual(backup_worker._json2_call("backup.job", "get_jobs"), [1, 2])
        self.assertEqual(self.seen, [self.OLD, self.NEW])  # one refusal, one retry with the rotated key
        self.assertEqual(backup_worker.ODOO_PASS, self.NEW)
        self.seen.clear()
        backup_worker._json2_call("backup.job", "get_jobs")
        self.assertEqual(self.seen, [self.NEW])  # the next call uses it at once

    # Tests [@ANCHOR: backup_management_main_odoo_apierror]
    def test_a_401_with_an_unchanged_or_unreadable_key_file_is_still_an_error_without_a_retry_loop(self):
        # Tests [@ANCHOR: backup_management:reload_odoo_key]
        for content in (f"ODOO_RPC_KEY={self.OLD}\n", "NOTHING=here\n", None):
            with self.subTest(content=content):
                self.seen.clear()
                if content is not None:
                    self._write_key_file(content)
                elif os.path.exists(self.env_file):
                    os.remove(self.env_file)
                with self.assertRaises(backup_worker.OdooAPIError) as caught:
                    backup_worker._json2_call("backup.job", "get_jobs")
                self.assertIn("401", str(caught.exception))
                self.assertEqual(self.seen, [self.OLD])


class NarrowCallTests(unittest.TestCase):
    """The daemon sets job state and the drill time through narrow methods, not the generic write."""

    def test_narrow_write_calls_fall_back_only_on_a_missing_method(self):
        # Tests [@ANCHOR: backup_management:narrow_write_calls]
        # [@ANCHOR: backup_management:test_narrow_write_calls_fall_back_only_on_a_missing_method]
        missing = backup_worker.OdooAPIError("JSON-2 API HTTP Error 404: no such method")
        with patch("main._json2_call", side_effect=[[1], [2]]) as call:
            self.assertEqual(backup_worker._narrow_call("backup.job", "report_state", {"state": "done"}, 5, [9], state="done"), [1])
        call.assert_called_once_with("backup.job", "report_state", svc_uid=5, ids=[9], state="done")
        with patch("main._json2_call", side_effect=[missing, [2]]) as call:  # a server older than this daemon
            self.assertEqual(backup_worker._narrow_call("backup.job", "report_state", {"state": "done"}, 5, [9], state="done"), [2])
        self.assertEqual(call.call_args_list[1].args[:2], ("backup.job", "write"))
        self.assertEqual(call.call_args_list[1].kwargs["vals"], {"state": "done"})
        refused = backup_worker.OdooUnavailableError("JSON-2 API HTTP Error 403: refused")
        with patch("main._json2_call", side_effect=refused) as call, self.assertRaises(backup_worker.OdooUnavailableError):
            backup_worker._narrow_call("backup.job", "report_state", {"state": "done"}, 5, [9], state="done")
        self.assertEqual(call.call_count, 1)  # a refusal never falls back to the broad write

    def test_a_server_error_that_quotes_a_404_does_not_fall_back(self):
        # Tests [@ANCHOR: backup_management:narrow_write_calls]
        for exc in (
            backup_worker.OdooUnavailableError("JSON-2 API HTTP Error 502: upstream said HTTP Error 404"),
            backup_worker.OdooAPIError("JSON-2 API HTTP Error 400: bad value 'HTTP Error 404'"),
        ):
            with patch("main._json2_call", side_effect=exc) as call, self.assertRaises(backup_worker.OdooAPIError):
                backup_worker._narrow_call("backup.job", "report_state", {"state": "done"}, 5, [9], state="done")
            self.assertEqual(call.call_count, 1)


class Guard(BaseHTTPRequestHandler):
    """The RPC guard's Unix socket stand-in: records (path, Host, Authorization, body) and answers `[1, 2]`."""
    seen = []

    def do_POST(self):
        Guard.seen.append((self.path, self.headers["Host"], self.headers["Authorization"], self.rfile.read(int(self.headers["Content-Length"]))))
        body = b'[1, 2]'
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


class UnixSocketTests(unittest.TestCase):
    def setUp(self):
        Guard.seen = []
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.socket_path = os.path.join(directory.name, "rpc.sock")
        server = socketserver.UnixStreamServer(self.socket_path, Guard)
        thread = threading.Thread(target=server.serve_forever, daemon=True)  # burn-ignore-test-daemon-thread: hermetic fixture, shut down in cleanup
        thread.start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)

    # [@ANCHOR: backup_management:test_a_unix_url_reaches_odoo_over_the_socket]
    def test_a_unix_url_reaches_odoo_over_the_socket(self):
        # Tests [@ANCHOR: backup_management:unix_opener]
        # Tests [@ANCHOR: backup_management:COMM_json2_call]
        with patch.object(backup_worker, "ODOO_URL", "unix://" + self.socket_path), patch.object(backup_worker, "ODOO_PASS", "secret-key"):
            self.assertEqual(backup_worker._json2_call("backup.job", "get_jobs", limit=2), [1, 2])
        self.assertEqual(Guard.seen, [("/json/2/backup.job/get_jobs", "unix-socket", "Bearer secret-key", b'{"limit": 2}')])

    def test_a_unix_url_with_nothing_listening_is_unavailable(self):
        with patch.object(backup_worker, "ODOO_URL", "unix://" + self.socket_path + ".none"), patch.object(backup_worker, "ODOO_PASS", "k"):
            with self.assertRaises(backup_worker.OdooUnavailableError):
                backup_worker._json2_call("backup.job", "get_jobs")


class TestJobThatCannotBeReportedIsRequeued(unittest.TestCase):
    """Ticket 116: with the worker's key refused, jobs 794 to 1019 (hourly sync_snapshots and the daily pgbackrest full) were consumed, could not even
    be marked "processing" or reported failed, and were acked: lost. They go back on the queue instead."""

    BODY = json.dumps({"job_id": 41, "engine": "pgbackrest", "target_path": "stanza", "config_id": 7})

    def _run(self, side_effect):
        ch, method = MagicMock(), MagicMock()
        method.delivery_tag = "tag-x"
        with patch("main._json2_call", side_effect=side_effect), patch("main.time.sleep") as sleeper:
            backup_worker.execute_job(ch, method, MagicMock(), self.BODY)
        return ch, sleeper

    # [@ANCHOR: backup_management:test_job_that_cannot_be_reported_is_requeued]
    def test_job_that_cannot_be_reported_is_requeued(self):
        # Tests [@ANCHOR: backup_management:odoo_unavailable_error]
        ch, sleeper = self._run(backup_worker.OdooUnavailableError("JSON-2 API HTTP Error 401: Invalid apikey"))
        ch.basic_nack.assert_called_once_with(delivery_tag="tag-x", requeue=True)
        ch.basic_ack.assert_not_called()
        sleeper.assert_called_once_with(backup_worker.REQUEUE_DELAY_SECONDS)

    def test_a_job_odoo_rejects_for_its_own_reasons_is_still_acked_not_looped(self):
        # Tests [@ANCHOR: backup_management:odoo_unavailable_error]
        ch, sleeper = self._run(backup_worker.OdooAPIError("JSON-2 API HTTP Error 404: no such job"))
        ch.basic_ack.assert_called_once_with(delivery_tag="tag-x")
        ch.basic_nack.assert_not_called()
        sleeper.assert_not_called()

    def test_a_failure_that_is_reported_is_acked_even_if_odoo_refused_the_first_call(self):
        # Tests [@ANCHOR: backup_management:odoo_unavailable_error]
        # The first call (state processing) is refused, the failure report then gets through: the job is recorded, so no requeue.
        ch, sleeper = self._run([backup_worker.OdooUnavailableError("503"), None, None, None])
        ch.basic_ack.assert_called_once_with(delivery_tag="tag-x")
        ch.basic_nack.assert_not_called()

    def test_http_statuses_map_to_the_unavailable_error(self):
        # Tests [@ANCHOR: backup_management:odoo_unavailable_error]
        for code, expected in ((401, True), (403, True), (502, True), (404, False), (400, False)):
            with self.subTest(code=code):
                error = urllib.error.HTTPError("http://x", code, "m", {}, io.BytesIO(b"{}"))
                with patch.object(backup_worker._OPENER, "open", side_effect=error), patch.object(
                    backup_worker, "_reload_odoo_key", return_value=False
                ):
                    with self.assertRaises(backup_worker.OdooAPIError) as caught:
                        backup_worker._json2_call("backup.job", "write")
                self.assertEqual(isinstance(caught.exception, backup_worker.OdooUnavailableError), expected)
        with patch.object(backup_worker._OPENER, "open", side_effect=urllib.error.URLError("refused")):
            with self.assertRaises(backup_worker.OdooUnavailableError):
                backup_worker._json2_call("backup.job", "write")


class _RedirectProbe:
    """Two real local servers: `url` answers every request with a 302 to the second, `sink`, which records the headers of
    whatever reaches it. A credential header that follows the redirect shows up in `sink_headers`; `first_headers` holds
    what the first server received, which proves the request did carry the credential."""

    def __init__(self):
        outer = self
        self.first_headers: list[dict[str, str]] = []
        self.sink_headers: list[dict[str, str]] = []

        class Sink(BaseHTTPRequestHandler):
            def _answer(self):
                outer.sink_headers.append({k.lower(): v for k, v in self.headers.items()})
                body = b"{}"
                self.send_response(200)
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            do_GET = do_POST = do_PUT = do_PATCH = _answer

            def log_message(self, *args):
                pass

        self.sink = HTTPServer(("127.0.0.1", 0), Sink)  # burn-ignore-test-local-server: hermetic stand-in for the host a redirect points at
        sink_url = f"http://127.0.0.1:{self.sink.server_port}/elsewhere"  # burn-ignore-test-local-server: hermetic stand-in for the host a redirect points at

        class First(BaseHTTPRequestHandler):
            def _answer(self):
                length = int(self.headers.get("Content-Length") or 0)
                if length:
                    self.rfile.read(length)
                outer.first_headers.append({k.lower(): v for k, v in self.headers.items()})
                self.send_response(302)
                self.send_header("Location", sink_url)
                self.send_header("Content-Length", "0")
                self.end_headers()

            do_GET = do_POST = do_PUT = do_PATCH = _answer

            def log_message(self, *args):
                pass

        self.first = HTTPServer(("127.0.0.1", 0), First)  # burn-ignore-test-local-server: hermetic stand-in for the credentialed API that answers with a redirect
        self.url = f"http://127.0.0.1:{self.first.server_port}"  # burn-ignore-test-local-server: hermetic stand-in for the credentialed API
        self._threads = [threading.Thread(target=s.serve_forever, daemon=True) for s in (self.sink, self.first)]  # burn-ignore-test-daemon-thread: two daemon threads of a hermetic fixture, both shut down in __exit__

    def __enter__(self):
        for thread in self._threads:
            thread.start()
        return self

    def __exit__(self, *exc):
        for server in (self.first, self.sink):
            server.shutdown()
            server.server_close()


class TestSidecarWaitOutlastsTheSidecarTimeout(unittest.TestCase):
    # Tests [@ANCHOR: backup_management:COMM_test_run_pgbackrest_via_sidecar]
    # The worker must not abandon (and delete the request of) a backup the sidecar is still allowed to run.

    def test_default_wait_exceeds_the_sidecar_run_timeout(self):
        self.assertGreater(backup_worker.PGBACKREST_SIDECAR_TIMEOUT, pgbackrest_sidecar.PGBACKREST_RUN_TIMEOUT)

    def test_a_backup_finishing_after_an_hour_is_still_collected(self):
        # Fake clock: each time.time() call advances 60 s; the sidecar's result shows up at 2 h.
        tmp = tempfile.mkdtemp(prefix="pgbackrest_wait_test_")
        self.addCleanup(shutil.rmtree, tmp, ignore_errors=True)
        clock = {"now": 0.0}
        result_path = os.path.join(tmp, "result-98.json")

        def fake_time():
            clock["now"] += 60
            if clock["now"] >= 7200 and not os.path.exists(result_path):
                with open(result_path, "w") as f:
                    json.dump({"return_code": 0, "output": "done"}, f)
            return clock["now"]

        mock_time = MagicMock()
        mock_time.time.side_effect = fake_time
        with patch.object(backup_worker, "PGBACKREST_SPOOL_DIR", tmp), patch.object(backup_worker, "time", mock_time):
            rc, out = backup_worker._run_pgbackrest_via_sidecar(["pgbackrest", "--stanza=main", "backup"], {}, 98)
        self.assertEqual((rc, out), (0, "done"))


class TestJson2CallRefusesARedirect(unittest.TestCase):
    # Tests [@ANCHOR: backup_management_main_no_redirect]
    def test_a_redirect_from_odoo_is_refused_and_the_key_never_reaches_the_second_host(self):
        # Tests [@ANCHOR: backup_management:no_redirect]
        # Tests [@ANCHOR: backup_management:COMM_json2_call]
        with _RedirectProbe() as probe, patch.object(backup_worker, "ODOO_URL", probe.url), \
                patch.object(backup_worker, "ODOO_PASS", "backup-key"), \
                patch.object(backup_worker, "_reload_odoo_key", return_value=False):
            with self.assertRaises(backup_worker.OdooAPIError) as raised:
                backup_worker._json2_call("backup.job", "write")
        self.assertIn("302", str(raised.exception))
        self.assertEqual(probe.first_headers[0]["authorization"], "Bearer backup-key")
        self.assertEqual(probe.sink_headers, [], "the redirect target must never be asked")


class TestKopiaPolicyFlagsPrecedeTheTarget(unittest.TestCase):
    # kopia treats everything after "--" as a positional target, so a policy command built as
    # "kopia policy set -- <target> --keep-daily=7" fails and never applies any retention.

    def test_policy_flags_come_before_the_double_dash(self):
        proc = MagicMock()
        proc.stdout.read.side_effect = [""]
        proc.wait.return_value = 0
        payload = {"job_id": 5, "engine": "kopia_policy", "target_path": "/data/my dir", "config_id": 2,
                   "keep_daily": 7, "keep_weekly": 4, "keep_monthly": 6, "exclude_patterns": "*.tmp"}
        with patch("main._json2_call"), patch("main.shutil.which", return_value="/usr/bin/kopia"), \
                patch("main.subprocess.Popen", return_value=proc) as popen:
            backup_worker.execute_job(MagicMock(), MagicMock(), MagicMock(), json.dumps(payload))
        cmd = popen.call_args.args[0]
        self.assertEqual(cmd[:3], ["kopia", "policy", "set"])
        self.assertEqual(cmd[-2:], ["--", "/data/my dir"])
        self.assertIn("--keep-daily=7", cmd[3:-2])
        self.assertIn("--add-ignore=*.tmp", cmd[3:-2])


class TestKopiaPolicyAlwaysKeepsTheNewestSnapshot(unittest.TestCase):
    # keep_daily may be 0 (the field allows it). "--keep-latest=0" then lets kopia's retention drop the
    # snapshot that was just taken, so the newest backup must always be kept.

    def test_zero_retention_still_keeps_the_latest_snapshot(self):
        proc = MagicMock()
        proc.stdout.read.side_effect = [""]
        proc.wait.return_value = 0
        payload = {"job_id": 6, "engine": "kopia_policy", "target_path": "/data/dir", "config_id": 2,
                   "keep_daily": 0, "keep_weekly": 0, "keep_monthly": 0}
        with patch("main._json2_call"), patch("main.shutil.which", return_value="/usr/bin/kopia"), \
                patch("main.subprocess.Popen", return_value=proc) as popen:
            backup_worker.execute_job(MagicMock(), MagicMock(), MagicMock(), json.dumps(payload))
        cmd = popen.call_args.args[0]
        self.assertIn("--keep-latest=1", cmd)
        self.assertNotIn("--keep-latest=0", cmd)
