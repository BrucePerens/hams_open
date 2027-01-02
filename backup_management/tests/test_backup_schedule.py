# Copyright © Bruce Perens K6BP. All Rights Reserved.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
"""pgBackRest "full every N days, incremental otherwise" and time-based retention: what each queued backup asks of the worker."""
import datetime
import json

import psycopg2
from odoo import fields
from odoo.exceptions import AccessError
from odoo.tools import mute_logger
from odoo.tests.common import tagged

from odoo.addons.zero_sudo.tests.common import HamsTransactionCase

_PUBLISH = "odoo.addons.backup_management.models.backup_config.publish_to_rabbitmq"


@tagged("post_install", "-at_install")
class TestBackupSchedule(HamsTransactionCase):
    def setUp(self):
        super().setUp()
        self.now = fields.Datetime.now()
        self.config = self._config("Weekly repo3", 3, full_backup_interval_days=7, retention_by_days=True, keep_daily=14)

    def _config(self, name, repo, **extra):
        return self.env["backup.config"].create(
            dict({"name": name, "engine": "pgbackrest", "target_path": "sched_stanza", "storage_type": "local",
                  "pgbackrest_repo": repo}, **extra)
        )

    def _snapshot(self, label, age, config=None):
        self.env["backup.snapshot"].create(
            {"config_id": (config or self.config).id, "snapshot_id": label, "start_time": self.now - age}
        )

    def _type(self):
        return self.config._pgbackrest_backup_type(self.now)

    def test_default_configuration_is_a_daily_full(self):
        config = self._config("Daily repo2", 2)
        self.assertEqual(config.full_backup_interval_days, 1)
        self.assertFalse(config.retention_by_days)
        self._snapshot("20261201-000000F", datetime.timedelta(hours=1), config)
        self.assertEqual(config._pgbackrest_backup_type(self.now), "full")

    # [@ANCHOR: backup_management:test_full_every_n_days_incremental_otherwise]
    def test_full_every_n_days_incremental_otherwise(self):
        # Tests [@ANCHOR: backup_management:pgbackrest_backup_type]
        self.assertEqual(self._type(), "full", "no backup at all")
        self._snapshot("20261201-000000F_20261202-000000I", datetime.timedelta(days=1))
        self.assertEqual(self._type(), "full", "an incremental alone is not a full")
        self._snapshot("20261201-000000F", datetime.timedelta(days=6))
        self.assertEqual(self._type(), "incr")
        later = datetime.timedelta(days=1) - datetime.timedelta(minutes=20)
        self.assertEqual(self.config._pgbackrest_backup_type(self.now + later), "full", "due on day 7 despite cron drift")
        self.assertEqual(self.config._pgbackrest_backup_type(self.now + datetime.timedelta(days=2)), "full", "missed: next run")

    def test_another_configurations_full_does_not_count(self):
        # Tests [@ANCHOR: backup_management:pgbackrest_backup_type]
        other = self._config("Other repo", 2)
        self._snapshot("20261201-000000F", datetime.timedelta(days=1), other)
        self.assertEqual(self._type(), "full")

    def test_the_queued_message_carries_the_type_and_retention(self):
        # Tests [@ANCHOR: backup_management:COMM_publish_to_worker]
        publish = self.safe_patch(_PUBLISH)
        self._snapshot("20261201-000000F", datetime.timedelta(days=1))
        self.env.cr.postcommit.clear()
        self.config.action_trigger_backup()
        self.env.cr.postcommit.run()
        payload = json.loads(publish.call_args.args[1])
        self.assertEqual(
            (payload["backup_type"], payload["retention_by_days"], payload["keep_daily"], payload["pgbackrest_repo"]),
            ("incr", True, 14, 3),
        )

    def _as_service(self):
        """The model as data/cron.xml runs it: the environment's user is the service account, not the test's superuser."""
        return self.env["backup.config"].with_user(self.env.ref("backup_management.user_backup_service_internal"))

    def test_scheduled_backup_cron_runs_as_the_service_account(self):
        # Tests [@ANCHOR: backup_management:COMM_cron_trigger_scheduled_backups]
        # Tests [@ANCHOR: backup_management:pgbackrest_backup_type]
        publish = self.safe_patch(_PUBLISH)
        self._snapshot("20261201-000000F", datetime.timedelta(days=1))
        self.env.flush_all()
        self.env.invalidate_all()
        self.env.cr.postcommit.clear()
        self._as_service().cron_trigger_scheduled_backups()
        self.env.cr.postcommit.run()
        sent = [json.loads(call.args[1]) for call in publish.call_args_list]
        self.assertEqual(
            [p["backup_type"] for p in sent if p["config_id"] == self.config.id], ["incr"],
            "the scheduled backup was not handed to the worker",
        )

    def test_sync_cron_and_worker_reports_run_as_the_service_account(self):
        # Tests [@ANCHOR: backup_management:COMM_cron_sync_all_backups]
        # Tests [@ANCHOR: backup_management:COMM_action_process_snapshot_data]
        # Tests [@ANCHOR: backup_management:COMM_auto_refresh_status]
        self.safe_patch(_PUBLISH)
        config = self._as_service().browse(self.config.id)
        start = int((self.now - datetime.timedelta(days=2)).replace(tzinfo=datetime.timezone.utc).timestamp())
        config.action_process_snapshot_data(
            [{"backup": [{"label": "20261201-000000F", "timestamp": {"start": start}, "info": {"size": 1}}]}], "pgbackrest"
        )
        config.write({"minimum_size_mb": 1, "restore_drill_script": "/var/lib/odoo/backups/drill.sh"})
        config.action_process_snapshot_data(
            [{"backup": [{"label": "20261202-000000F", "timestamp": {"start": start}, "info": {"size": 1}}]}], "pgbackrest"
        )
        self.env.flush_all()
        self.env.invalidate_all()
        self._as_service().cron_sync_all_backups()
        self.env["backup.job"].with_user(config.env.user)._auto_refresh_status()
        self.env.flush_all()
        bodies = self.env["mail.message"].search([("model", "=", "backup.config"), ("res_id", "=", config.id)]).mapped("body")
        self.assertTrue(any("Stale Backup Alert" in body for body in bodies), "the failure report was not recorded")

    def test_a_refused_publish_leaves_no_pending_job(self):
        # Tests [@ANCHOR: backup_management:COMM_publish_to_worker]
        publish = self.safe_patch(_PUBLISH)
        refuse = self.safe_patch_object(type(self.config), "_pgbackrest_backup_type", side_effect=AccessError("refused"))
        self.env.cr.postcommit.clear()
        self._as_service().cron_trigger_scheduled_backups()
        self.env.cr.postcommit.run()
        jobs = self.env["backup.job"].search([("config_id", "=", self.config.id)])
        self.assertTrue(refuse.called)
        self.assertFalse(jobs, "a job that was never published was left behind")
        self.assertFalse(publish.called)
        self.assertTrue(
            self.env["mail.message"].search(
                [("model", "=", "backup.config"), ("res_id", "=", self.config.id), ("body", "ilike", "backup refused")]
            ),
            "the refusal was not reported",
        )

    def test_service_account_only_reads_snapshots(self):
        # Tests [@ANCHOR: backup_management_backup_snapshot_backup_snapshot]
        model = self.env["backup.snapshot"].with_user(self.env.ref("backup_management.user_backup_service_internal"))
        self.assertTrue(model.has_access("read"))
        for operation in ("write", "create", "unlink"):
            self.assertFalse(model.has_access(operation), operation)

    def test_interval_below_one_day_is_refused(self):
        # Tests [@ANCHOR: backup_management_backup_config_backup_config]
        with self.assertRaises(psycopg2.IntegrityError), mute_logger("odoo.sql_db"):
            with self.env.cr.savepoint():
                self._config("Bad", 4, full_backup_interval_days=0)
                self.env.flush_all()
