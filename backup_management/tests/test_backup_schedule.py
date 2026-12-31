# Copyright © Bruce Perens K6BP. All Rights Reserved.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
"""pgBackRest "full every N days, incremental otherwise" and time-based retention: what each queued backup asks of the worker."""
import datetime
import json

import psycopg2
from odoo import fields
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

    def test_interval_below_one_day_is_refused(self):
        # Tests [@ANCHOR: backup_management_backup_config_backup_config]
        with self.assertRaises(psycopg2.IntegrityError), mute_logger("odoo.sql_db"):
            with self.env.cr.savepoint():
                self._config("Bad", 4, full_backup_interval_days=0)
                self.env.flush_all()
