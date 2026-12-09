# -*- coding: utf-8 -*-
# Copyright © Bruce Perens K6BP. All Rights Reserved.
# This software is released under the AGPL-3.0-or-later License.
import datetime
import shutil
import os
import logging

from odoo import fields, _
from odoo.tests.common import tagged
from odoo.addons.zero_sudo.tests.real_transaction import RealTransactionCase
from odoo.exceptions import UserError

_logger = logging.getLogger(__name__)


class _AcceptingChannel:
    """Stub AMQP channel that accepts every publish and records it."""

    def __init__(self):
        self.sent = []

    def basic_publish(self, **kwargs):
        self.sent.append(kwargs)


@tagged("post_install", "-at_install")
class TestBackupManagement(RealTransactionCase):
    def tearDown(self):
        if self.config_kopia and self.config_kopia.exists():
            self.config_kopia.unlink()
        if self.config_pg and self.config_pg.exists():
            self.config_pg.unlink()
        self.env.cr.commit()
        if os.path.exists("/var/lib/odoo/backup_repo"):
            if os.path.isdir("/var/lib/odoo/backup_repo"):
                shutil.rmtree("/var/lib/odoo/backup_repo")
            else:
                os.remove("/var/lib/odoo/backup_repo")
        super().tearDown()

    def setUp(self):
        self.config_kopia = False
        self.config_pg = False
        super().setUp()

        # Safely isolate the shutil mock to strictly the current test instance Context
        orig_which = shutil.which

        def mock_which(cmd, mode=os.F_OK, path=None):
            if cmd in ("kopia", "etcd"):
                return None
            return orig_which(cmd, mode, path)

        self.safe_patch("shutil.which", side_effect=mock_which)

        self.env.user.write(
            {
                "group_ids": [
                    (4, self.env.ref("backup_management.group_backup_admin").id)
                ]
            }
        )
        if os.path.exists("/var/lib/odoo/backup_repo"):
            if os.path.isdir("/var/lib/odoo/backup_repo"):
                shutil.rmtree("/var/lib/odoo/backup_repo")
            else:
                os.remove("/var/lib/odoo/backup_repo")
        self.admin = self.env.ref("base.user_admin")
        self.config_kopia = self.env["backup.config"].create(
            {
                "name": "Test Kopia",
                "engine": "kopia",
                "target_path": "/var/lib/odoo/backup_repo",
            }
        )
        self.config_pg = self.env["backup.config"].create(
            {"name": "Test PG", "engine": "pgbackrest", "target_path": "main"}
        )

    def test_01b_sync_kopia_triggered(self):
        # Tests [@ANCHOR: backup_management:COMM_backup_sync_kopia]

        # Tests [@ANCHOR: backup_management:COMM_upsert_snapshots_procedure]

        # Tests [@ANCHOR: backup_management:COMM_upsert_snapshots_roundtrip_optimization]
        self.config_kopia.action_sync_snapshots()
        job = self.env["backup.job"].search(
            [("config_id", "=", self.config_kopia.id)], order="id desc", limit=1
        )
        msg = (
            "[!] DIAGNOSTIC FOR AI: Kopia sync did not create a backup.job record. "
            "Ensure action_sync_snapshots() correctly calls _publish_to_worker()."
        )
        self.assertTrue(job.exists(), msg)
        self.assertEqual(job.state, "pending")

    def test_02_sync_pgbackrest_triggered(self):
        # Tests [@ANCHOR: backup_management:COMM_backup_sync_pgbackrest]
        self.config_pg.action_sync_snapshots()
        job = self.env["backup.job"].search(
            [("config_id", "=", self.config_pg.id)], order="id desc", limit=1
        )
        msg = (
            "[!] DIAGNOSTIC FOR AI: pgBackRest sync did not create a backup.job record. "
            "Check action_sync_snapshots() logic."
        )
        self.assertTrue(job.exists(), msg)
        self.assertEqual(job.state, "pending")

    def test_04_cron_trigger(self):
        # Tests [@ANCHOR: backup_management:COMM_test_backup_cron]

        # Tests [@ANCHOR: backup_management:COMM_cron_sync_all_backups]

        # Tests [@ANCHOR: backup_management:COMM_backup_pager_synergy]
        self.env.ref("backup_management.cron_sync_backups")._trigger()

        self.env["backup.snapshot"].create(
            {
                "config_id": self.config_kopia.id,
                "snapshot_id": "stale_snap",
                "start_time": fields.Datetime.now() - datetime.timedelta(hours=30),
                "size_bytes": 1000,
                "status": "completed",
            }
        )

        self.config_kopia.message_post(body=_("Verifying failure reporting mechanism"))

        messages_before = self.env["mail.message"].search_count([("model", "=", "backup.config"), ("res_id", "=", self.config_kopia.id)])
        self.env["backup.config"].cron_sync_all_backups()
        messages_after = self.env["mail.message"].search_count([("model", "=", "backup.config"), ("res_id", "=", self.config_kopia.id)])
        self.assertGreater(messages_after, messages_before)

        jobs = self.env["backup.job"].search([("config_id", "=", self.config_kopia.id)], limit=100)
        self.assertTrue(jobs)

    def test_05b_cron_trigger_goes_on_past_a_config_whose_stored_path_is_refused(self):
        # Tests [@ANCHOR: backup_management:COMM_cron_trigger_scheduled_backups]
        # A path stored before the allowed bases changed passes no constraint now; the first such row used to abort the
        # whole run, so no configuration after it got its backup.
        channel = _AcceptingChannel()
        self.safe_patch_object(
            type(self.env["hams_rabbitmq.pool"]), "_get_channel", return_value=channel
        )
        self.env.cr.execute(
            "UPDATE backup_config SET target_path = %s WHERE id = %s", ["/etc", self.config_kopia.id]
        )
        self.env.invalidate_all()
        self.env["backup.config"].cron_trigger_scheduled_backups()
        pg_job = self.env["backup.job"].search([("config_id", "=", self.config_pg.id)], limit=1)
        self.assertTrue(pg_job.exists(), "[!] DIAGNOSTIC FOR AI: one refused path stopped the scheduled backup of every later config.")
        refused = self.env["mail.message"].search(
            [("model", "=", "backup.config"), ("res_id", "=", self.config_kopia.id), ("body", "ilike", "backup refused")]
        )
        self.assertTrue(refused, "[!] DIAGNOSTIC FOR AI: the refused configuration was not reported.")

    def test_04b_cron_sync_goes_on_past_a_config_whose_stored_path_is_refused(self):
        # Tests [@ANCHOR: backup_management:COMM_cron_sync_all_backups]
        # A path stored before the allowed bases changed passes no constraint now; the first such row used to abort the
        # whole run, so no other configuration was synced or checked for a stale backup.
        channel = _AcceptingChannel()
        self.safe_patch_object(
            type(self.env["hams_rabbitmq.pool"]), "_get_channel", return_value=channel
        )
        self.env.cr.execute(
            "UPDATE backup_config SET target_path = %s WHERE id = %s", ["/etc", self.config_kopia.id]
        )
        self.env.invalidate_all()
        self.env["backup.config"].cron_sync_all_backups()
        pg_job = self.env["backup.job"].search([("config_id", "=", self.config_pg.id)], limit=1)
        self.assertTrue(pg_job.exists(), "[!] DIAGNOSTIC FOR AI: one refused path stopped the sync of every later config.")
        refused = self.env["mail.message"].search(
            [("model", "=", "backup.config"), ("res_id", "=", self.config_kopia.id), ("body", "ilike", "sync refused")]
        )
        self.assertTrue(refused, "[!] DIAGNOSTIC FOR AI: the refused configuration was not reported.")

    def test_05_cron_trigger_scheduled_backups_creates_a_real_job_for_every_config(self):
        # Tests [@ANCHOR: backup_management:COMM_test_cron_trigger_scheduled_backups]

        # Tests [@ANCHOR: backup_management:COMM_cron_trigger_scheduled_backups]
        # action_trigger_backup() (the method that actually runs a real backup) needs a
        # scheduled caller; otherwise only the "Run Backup Now" UI button and this module's own
        # tests would ever call it. cron_sync_all_backups()
        # (test_04 above) only ever SYNCS existing snapshots; it never creates a new one. This
        # confirms the new daily cron's own code method actually creates a real, pending
        # backup.job for every configured backup.config, not just that the method runs clean.
        channel = _AcceptingChannel()
        self.safe_patch_object(
            type(self.env["hams_rabbitmq.pool"]), "_get_channel", return_value=channel
        )
        jobs_before = self.env["backup.job"].search_count(
            [("config_id", "in", [self.config_kopia.id, self.config_pg.id])]
        )
        self.env["backup.config"].cron_trigger_scheduled_backups()

        kopia_job = self.env["backup.job"].search(
            [("config_id", "=", self.config_kopia.id)], order="id desc", limit=1
        )
        pg_job = self.env["backup.job"].search(
            [("config_id", "=", self.config_pg.id)], order="id desc", limit=1
        )
        msg = (
            "[!] DIAGNOSTIC FOR AI: cron_trigger_scheduled_backups() did not create a real "
            "backup.job for every backup.config -- the scheduled-backup cron is a no-op."
        )
        self.assertTrue(kopia_job.exists(), msg)
        self.assertTrue(pg_job.exists(), msg)
        self.assertEqual(kopia_job.state, "pending")
        self.assertEqual(pg_job.state, "pending")
        jobs_after = self.env["backup.job"].search_count(
            [("config_id", "in", [self.config_kopia.id, self.config_pg.id])]
        )
        self.assertEqual(
            jobs_after,
            jobs_before + 2,
            "Expected exactly one new backup.job per config, not zero and not a thrash of "
            "repeated jobs.",
        )

    def test_05c_cron_trigger_does_not_queue_a_backup_behind_one_still_pending_or_running(self):
        # Tests [@ANCHOR: backup_management:COMM_cron_trigger_scheduled_backups]
        # Two runs over the same configs (a worker that was down, a long backup, or "Run Backup Now" first) must leave one
        # backup job per config, not one per run.
        channel = _AcceptingChannel()
        self.safe_patch_object(
            type(self.env["hams_rabbitmq.pool"]), "_get_channel", return_value=channel
        )
        configs = [self.config_kopia.id, self.config_pg.id]
        self.env["backup.config"].cron_trigger_scheduled_backups()
        first = self.env["backup.job"].search_count([("config_id", "in", configs)])
        self.env["backup.config"].cron_trigger_scheduled_backups()
        self.assertEqual(
            self.env["backup.job"].search_count([("config_id", "in", configs)]), first,
            "[!] DIAGNOSTIC FOR AI: a second scheduled run queued another backup behind one still pending.",
        )
        self.env["backup.job"].search([("config_id", "in", configs)]).write({"state": "processing"})
        self.env["backup.config"].cron_trigger_scheduled_backups()
        self.assertEqual(self.env["backup.job"].search_count([("config_id", "in", configs)]), first)
        self.env["backup.job"].search([("config_id", "in", configs)]).write({"state": "done"})
        self.env["backup.config"].cron_trigger_scheduled_backups()
        self.assertGreater(self.env["backup.job"].search_count([("config_id", "in", configs)]), first)

    def test_07_orchestration_trigger(self):
        # Tests [@ANCHOR: backup_management:COMM_test_backup_orchestration]

        # Tests [@ANCHOR: backup_management:COMM_backup_trigger_execution]
        # The commit below runs the real deferred RabbitMQ send. A failed send
        # now fails the job (see publish_to_rabbitmq), so this test -- which is
        # about orchestration, not the broker -- gives the pool an accepting
        # stub channel instead of depending on a broker being reachable.
        channel = _AcceptingChannel()
        self.safe_patch_object(
            type(self.env["hams_rabbitmq.pool"]), "_get_channel", return_value=channel
        )
        res_kopia = self.config_kopia.action_trigger_backup()
        res_pg = self.config_pg.action_trigger_backup()

        msg_kopia = (
            "[!] DIAGNOSTIC FOR AI: action_trigger_backup() for Kopia should return "
            "an ir.actions.act_window for backup.job."
        )
        self.assertEqual(res_kopia.get("res_model"), "backup.job", msg_kopia)
        msg_pg = (
            "[!] DIAGNOSTIC FOR AI: action_trigger_backup() for pgBackRest should return "
            "an ir.actions.act_window for backup.job."
        )
        self.assertEqual(res_pg.get("res_model"), "backup.job", msg_pg)

        self.env.cr.commit()
        self.assertEqual(len(channel.sent), 2, "each trigger must publish one task")

        job_kopia = self.env["backup.job"].search(
            [("config_id", "=", self.config_kopia.id)], limit=1
        )
        msg_k_job = (
            "[!] DIAGNOSTIC FOR AI: Kopia orchestration trigger failed to create "
            "a job record."
        )
        self.assertTrue(job_kopia.exists(), msg_k_job)
        self.assertEqual(job_kopia.state, "pending")

        job_pg = self.env["backup.job"].search(
            [("config_id", "=", self.config_pg.id)], limit=1
        )
        msg_pg_job = (
            "[!] DIAGNOSTIC FOR AI: pgBackRest orchestration trigger failed to create "
            "a job record."
        )
        self.assertTrue(job_pg.exists(), msg_pg_job)
        self.assertEqual(job_pg.state, "pending")

    def test_08_apply_policies_triggered(self):
        # Tests [@ANCHOR: backup_management:COMM_backup_apply_policies]

        # Tests [@ANCHOR: backup_management:COMM_test_apply_policies]
        self.config_kopia.keep_daily = 7
        self.config_kopia.exclude_patterns = "*.log"
        self.config_kopia.action_apply_policies()
        job = self.env["backup.job"].search(
            [("config_id", "=", self.config_kopia.id)], order="id desc", limit=1
        )
        self.assertTrue(job.exists())
        self.assertEqual(job.state, "pending")

    def test_08b_apply_policies_skips_non_kopia_configs(self):
        # Tests [@ANCHOR: backup_management:COMM_backup_apply_policies]
        # Policies are a Kopia-only concept -- applying them to a pgbackrest config
        # would queue an always-failing kopia_policy job against the wrong
        # tool. No job should be queued for a non-kopia config at all.
        job_count_before = self.env["backup.job"].search_count(
            [("config_id", "=", self.config_pg.id)]
        )
        self.config_pg.action_apply_policies()
        job_count_after = self.env["backup.job"].search_count(
            [("config_id", "=", self.config_pg.id)]
        )
        self.assertEqual(job_count_after, job_count_before)

    def test_08c_restore_drill_triggered(self):
        # Tests [@ANCHOR: backup_management:COMM_execute_restore_drill]
        self.config_kopia.restore_drill_script = "/opt/hams/backup/test_restore.sh"
        self.config_kopia.last_drill_time = fields.Datetime.now() - datetime.timedelta(
            days=8
        )
        self.env["backup.config"].cron_sync_all_backups()
        job = self.env["backup.job"].search(
            [("config_id", "=", self.config_kopia.id)], order="id desc", limit=1
        )
        self.assertTrue(job.exists())
        self.assertEqual(job.state, "pending")

    def test_08d_kopia_auto_download(self):
        # Tests [@ANCHOR: backup_management:get_executable]
        # Tests [@ANCHOR: backup_management:COMM_test_kopia_auto_download]
        mock_ensure = self.safe_patch_object(
            type(self.env["binary.manifest"]), "ensure_executable", return_value="/opt/kopia"
        )

        self.config_kopia.message_post(body=_("Simulating executable resolution logs"))

        exe_path = self.config_kopia._get_executable("kopia")
        mock_ensure.assert_called_once_with("kopia")
        self.assertEqual(exe_path, "/opt/kopia")

    def test_08e_security_path_validation(self):
        with self.assertRaises(UserError):
            self.config_kopia.write({"target_path": "/etc/shadow"})
            self.env.flush_all()

        with self.assertRaises(UserError):
            self.config_kopia.write({"restore_drill_script": "/root/hack.sh"})
            self.env.flush_all()

    def test_09_board_data_rpc(self):
        # Tests [@ANCHOR: backup_management:COMM_backup_board_data]

        # Tests [@ANCHOR: backup_management:COMM_action_test_connection]

        # Tests [@ANCHOR: backup_management:COMM_action_view_latest_job]

        # Tests [@ANCHOR: backup_management:COMM_auto_refresh_status]
        data = self.env["backup.config"].get_board_data()
        self.assertIsInstance(data, list)

        # Test action_test_connection
        self.config_kopia.action_test_connection()

        # Test action_view_latest_job
        self.config_kopia.action_view_latest_job()

        # Test auto_refresh_status
        self.env["backup.job"]._auto_refresh_status()

    def test_10_restore_command_computation(self):
        # Tests [@ANCHOR: backup_management:COMM_backup_restore_command]

        # Tests [@ANCHOR: test_restore_command_computation]
        snap = self.env["backup.snapshot"].create(
            {
                "config_id": self.config_kopia.id,
                "snapshot_id": "snap_123",
                "start_time": fields.Datetime.now(),
            }
        )
        self.assertIn("kopia restore snap_123", snap.restore_command)

    def test_05_views(self):
        # Tests [@ANCHOR: backup_management:COMM_test_backup_view]
        v1 = self.env["backup.config"].get_view(view_type="list")
        self.assertIn("name", v1["arch"])

        v2 = self.env["backup.job"].get_view(view_type="form")
        self.assertIn("output_log", v2["arch"])

        v3 = self.env["backup.job"].get_view(view_type="list")
        self.assertIn("state", v3["arch"])

        v4 = self.env["backup.restore.wizard"].get_view(view_type="form")
        self.assertNotIn("restore_target_path", v4["arch"])

    def test_11_trigger_kopia_and_pgbackrest(self):
        # Tests [@ANCHOR: test_trigger_kopia_and_pgbackrest]
        self.config_kopia.action_trigger_backup()
        self.config_pg.action_trigger_backup()
        jobs = self.env["backup.job"].search(
            [("config_id", "in", [self.config_kopia.id, self.config_pg.id])], limit=100
        )
        self.assertEqual(len(jobs), 2)

    def test_12_documentation_installation(self):
        # Tests [@ANCHOR: backup_management:COMM_backup_doc_injection]
        article = self.env["knowledge.article"].search(
            [("name", "=", "Backup Management")], limit=1
        )
        msg_doc = (
            "[!] DIAGNOSTIC FOR AI: Backup documentation article 'Backup Management' not found. "
            "Verify the 'knowledge_docs' manifest entry and the bootstrap mechanism."
        )
        self.assertTrue(article.exists(), msg_doc)
        msg_body = (
            "[!] DIAGNOSTIC FOR AI: Backup documentation body content is missing "
            "expected headers. Check data/documentation.html."
        )
        self.assertIn("Backup Management User Guide", article.body, msg_body)

    def test_13_restore_action(self):
        # Tests [@ANCHOR: backup_management:COMM_backup_trigger_restore]
        self.assertIsNotNone(self.env)
        self.safe_patch("pika.BlockingConnection")  # burn-ignore-pika: [@ANCHOR: backup_management:COMM_test_restore_action]
        snap = self.env["backup.snapshot"].create(
            {
                "config_id": self.config_kopia.id,
                "snapshot_id": "snap_rest",
            }
        )
        wizard = self.env["backup.restore.wizard"].create(
            {
                "snapshot_id": snap.id,
                "restore_target_path": "/var/lib/odoo/backups/restore_target",
            }
        )
        res = wizard.action_restore()
        self.assertEqual(res.get("res_model"), "backup.job")
        job = self.env["backup.job"].browse(res.get("res_id"))
        self.assertEqual(job.config_id, self.config_kopia)

    # [@ANCHOR: backup_management:test_backup_job_problems]
    def test_backup_job_problems_reports_failed_and_missing_successful_jobs(self):
        # Tests [@ANCHOR: backup_management:backup_job_problems]
        # Ticket 116: every job failed for nine days and nothing said so again after the first alert.
        config = self.config_kopia
        Job = self.env["backup.job"]
        now = fields.Datetime.now()
        Job.search([("config_id", "=", config.id)]).unlink()
        self.assertEqual(config._backup_job_problems(now), [])  # no job at all: a new configuration is not alarming

        def make(state, hours_ago):
            job = Job.create({"config_id": config.id, "job_type": "kopia", "state": state})
            self.env.cr.execute(
                "UPDATE backup_job SET create_date = %s WHERE id = %s", (now - datetime.timedelta(hours=hours_ago), job.id)
            )
            job.invalidate_recordset(["create_date"])
            return job

        make("done", 30)
        make("failed", 3)
        make("failed", 2)
        problems = config._backup_job_problems(now)
        self.assertEqual(len(problems), 1)  # two failures are not three, but no success within 26 hours
        self.assertIn("No Successful Backup Job", problems[0])
        make("failed", 1)
        problems = config._backup_job_problems(now)
        self.assertEqual(len(problems), 2)
        self.assertTrue(any("Backup Jobs Failing" in p for p in problems))
        make("done", 0.5)
        self.assertEqual(config._backup_job_problems(now), [])  # a recent success clears both
        Job.search([("config_id", "=", config.id)]).unlink()
        make("failed", 1)
        self.assertEqual(config._backup_job_problems(now), [])  # nothing older than 26 hours: not judged yet

    def test_cron_sync_all_backups_reports_job_problems_every_run(self):
        # Tests [@ANCHOR: backup_management:backup_job_problems]
        # Tests [@ANCHOR: backup_management:COMM_cron_sync_all_backups]
        config = self.config_kopia
        now = fields.Datetime.now()
        job = self.env["backup.job"].create({"config_id": config.id, "job_type": "kopia", "state": "failed"})
        self.env.cr.execute(
            "UPDATE backup_job SET create_date = %s WHERE id = %s", (now - datetime.timedelta(hours=40), job.id)
        )
        reported = self.safe_patch_object(type(config), "report_backup_failure")
        self.safe_patch_object(type(config), "action_sync_snapshots")
        self.env["backup.config"].cron_sync_all_backups()
        self.assertTrue(any("No Successful Backup Job" in c.args[0] for c in reported.call_args_list))

    def test_cron_sync_all_backups_alerts_for_old_config_without_snapshot_or_with_future_snapshot(self):
        # Tests [@ANCHOR: backup_management:COMM_cron_sync_all_backups]
        config = self.config_kopia
        now = fields.Datetime.now()
        self.env["backup.job"].search([("config_id", "=", config.id)]).unlink()
        self.env["backup.snapshot"].search([("config_id", "=", config.id)]).unlink()
        reported = self.safe_patch_object(type(config), "report_backup_failure")
        self.safe_patch_object(type(config), "action_sync_snapshots")

        def stale_alerts():
            reported.reset_mock()
            self.env["backup.config"].cron_sync_all_backups()
            return [c for c in reported.call_args_list if "Stale Backup Alert" in c.args[0] and config.name in c.args[0]]

        self.assertEqual(stale_alerts(), [])  # a new config with no snapshot is not alarming
        self.env.cr.execute(
            "UPDATE backup_config SET create_date = %s WHERE id = %s", (now - datetime.timedelta(hours=40), config.id)
        )
        config.invalidate_recordset(["create_date"])
        self.assertEqual(len(stale_alerts()), 1)  # old config, no snapshot at all
        self.env["backup.snapshot"].create(
            {"config_id": config.id, "snapshot_id": "snap_future", "start_time": now + datetime.timedelta(days=3)}
        )
        self.assertEqual(len(stale_alerts()), 1)  # a snapshot dated in the future does not count
        self.env["backup.snapshot"].create(
            {"config_id": config.id, "snapshot_id": "snap_recent", "start_time": now - datetime.timedelta(hours=1)}
        )
        self.assertEqual(stale_alerts(), [])

    def test_cron_sync_all_backups_a_partial_snapshot_does_not_count_as_fresh(self):
        # Tests [@ANCHOR: backup_management:COMM_cron_sync_all_backups]
        # A kopia snapshot with unreadable files (status "partial") is not a complete copy: it must not hide staleness.
        config = self.config_kopia
        now = fields.Datetime.now()
        self.env["backup.job"].search([("config_id", "=", config.id)]).unlink()
        self.env["backup.snapshot"].search([("config_id", "=", config.id)]).unlink()
        self.env.cr.execute(
            "UPDATE backup_config SET create_date = %s WHERE id = %s", (now - datetime.timedelta(hours=40), config.id)
        )
        config.invalidate_recordset(["create_date"])
        reported = self.safe_patch_object(type(config), "report_backup_failure")
        self.safe_patch_object(type(config), "action_sync_snapshots")

        def stale_alerts():
            reported.reset_mock()
            self.env["backup.config"].cron_sync_all_backups()
            return [c for c in reported.call_args_list if "Stale Backup Alert" in c.args[0] and config.name in c.args[0]]

        self.env["backup.snapshot"].create(
            {"config_id": config.id, "snapshot_id": "snap_part", "status": "partial",
             "start_time": now - datetime.timedelta(hours=1)}
        )
        self.assertEqual(len(stale_alerts()), 1)
        self.env["backup.snapshot"].create(
            {"config_id": config.id, "snapshot_id": "snap_ok", "status": "completed",
             "start_time": now - datetime.timedelta(hours=2)}
        )
        self.assertEqual(stale_alerts(), [])

    def test_backup_job_problems_ignore_sync_and_other_non_backup_jobs(self):
        # Tests [@ANCHOR: backup_management:backup_job_problems]
        # Hourly sync_snapshots jobs succeed while every real backup job fails: they must not hide the failure.
        config = self.config_kopia
        Job = self.env["backup.job"]
        now = fields.Datetime.now()
        Job.search([("config_id", "=", config.id)]).unlink()

        def make(action, state, hours_ago):
            job = Job.create({"config_id": config.id, "job_type": "kopia", "action": action, "state": state})
            self.env.cr.execute(
                "UPDATE backup_job SET create_date = %s WHERE id = %s", (now - datetime.timedelta(hours=hours_ago), job.id)
            )
            job.invalidate_recordset(["create_date"])

        make("kopia", "failed", 40)
        for hours_ago in (3, 2, 1, 0.5):
            make("sync_snapshots", "done", hours_ago)
        problems = config._backup_job_problems(now)
        self.assertTrue(any("No Successful Backup Job" in p for p in problems))
        make("kopia", "done", 0.2)
        self.assertEqual(config._backup_job_problems(now), [])

    def test_publish_to_worker_records_the_action_on_the_job(self):
        # Tests [@ANCHOR: backup_management:COMM_backup_trigger_execution]
        config = self.config_kopia
        self.safe_patch("pika.BlockingConnection")  # burn-ignore-pika: see test_13_restore_action
        Job = self.env["backup.job"]
        Job.search([("config_id", "=", config.id)]).unlink()
        config.action_trigger_backup()
        config._publish_to_worker("sync_snapshots")
        self.assertEqual(sorted(Job.search([("config_id", "=", config.id)]).mapped("action")), ["kopia", "sync_snapshots"])

    def test_cron_sync_all_backups_sends_one_report_per_config(self):
        # Tests [@ANCHOR: backup_management:COMM_cron_sync_all_backups]
        # pager.incident drops a second report for the same source within 60 s, so the stale alert and the job problem
        # of one configuration must arrive in ONE report.
        config = self.config_kopia
        now = fields.Datetime.now()
        job = self.env["backup.job"].create({"config_id": config.id, "job_type": "kopia", "state": "failed"})
        self.env.cr.execute(
            "UPDATE backup_job SET create_date = %s WHERE id = %s", (now - datetime.timedelta(hours=40), job.id)
        )
        self.env["backup.snapshot"].search([("config_id", "=", config.id)]).unlink()
        self.env["backup.snapshot"].create(
            {"config_id": config.id, "snapshot_id": "snap_old", "start_time": now - datetime.timedelta(hours=40)}
        )
        reported = self.safe_patch_object(type(config), "report_backup_failure")
        self.safe_patch_object(type(config), "action_sync_snapshots")
        self.env["backup.config"].cron_sync_all_backups()
        mine = [c for c in reported.call_args_list if config.name in c.args[0]]
        self.assertEqual(len(mine), 1)
        self.assertIn("Stale Backup Alert", mine[0].args[0])
        self.assertIn("No Successful Backup Job", mine[0].args[0])

    def test_cron_does_not_queue_a_second_restore_drill_while_one_is_active(self):
        # Tests [@ANCHOR: backup_management:COMM_execute_restore_drill]
        # Tests [@ANCHOR: backup_management:COMM_cron_sync_all_backups]
        config = self.config_kopia
        config.restore_drill_script = "/opt/hams/backup/test_restore.sh"
        config.last_drill_time = fields.Datetime.now() - datetime.timedelta(days=8)
        self.safe_patch_object(type(config), "action_sync_snapshots")
        Job = self.env["backup.job"]
        drills = [("config_id", "=", config.id), ("action", "=", "restore_drill")]
        Job.search(drills).unlink()
        self.env["backup.config"].cron_sync_all_backups()
        self.env["backup.config"].cron_sync_all_backups()  # the next hourly run, the drill still queued
        self.assertEqual(Job.search_count(drills), 1)
        Job.search(drills).write({"state": "failed"})  # a failed drill never moved last_drill_time: it is queued again
        self.env["backup.config"].cron_sync_all_backups()
        self.assertEqual(Job.search_count(drills), 2)
