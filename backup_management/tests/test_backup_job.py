# -*- coding: utf-8 -*-
# Copyright © Bruce Perens K6BP. All Rights Reserved.
# This software is released under the AGPL-3.0-or-later License.
from odoo import fields
from odoo.exceptions import ValidationError
from odoo.tests.common import tagged
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase


@tagged("post_install", "-at_install")
class TestBackupJob(HamsTransactionCase):
    def setUp(self):
        super().setUp()
        self.config = self.env["backup.config"].create(
            {
                "name": "Job Test Config",
                "engine": "kopia",
                "target_path": "/var/lib/odoo/backups/job_test",
            }
        )
        self.job = self.env["backup.job"].create(
            {
                "config_id": self.config.id,
                "job_type": "kopia",
                "state": "pending",
            }
        )

    def test_append_log_accumulates_deltas_instead_of_overwriting(self):
        # Tests [@ANCHOR: backup_management:COMM_append_log]
        self.assertFalse(self.job.output_log)
        self.job.append_log("first chunk\n")
        self.assertEqual(self.job.output_log, "first chunk\n")
        self.job.append_log("second chunk\n")
        self.assertEqual(self.job.output_log, "first chunk\nsecond chunk\n")

    def test_a_finished_job_cannot_be_reported_into_another_state(self):
        # Tests [@ANCHOR: backup_management:job_report_state]
        # A redelivered message (or a second daemon) must not turn a done or failed job back into "processing", nor a done
        # one into "failed".
        self.job.report_state("done")
        for state in ("processing", "failed"):
            with self.subTest(state=state), self.assertRaises(ValidationError):
                self.job.report_state(state)
            self.assertEqual(self.job.state, "done")
        self.job.report_state("done")
        self.job.state = "failed"
        with self.assertRaises(ValidationError):
            self.job.report_state("processing")
        self.assertEqual(self.job.state, "failed")
    def test_append_log_stops_growing_at_the_cap(self):
        # Tests [@ANCHOR: backup_management:COMM_append_log]
        cap = self.env["backup.job"].OUTPUT_LOG_MAX_CHARS
        self.job.append_log("x" * (cap - 10))
        self.job.append_log("y" * 100)
        self.job.append_log("z" * 100)
        self.assertLessEqual(len(self.job.output_log), cap + 200)
        self.assertTrue(self.job.output_log.startswith("x" * 100))
        self.assertEqual(self.job.output_log.count("[SYSTEM] Log limit reached"), 1)
        self.assertNotIn("z", self.job.output_log)

    def test_action_refresh_status_is_a_ui_no_op_that_returns_true(self):
        # Tests [@ANCHOR: backup_management:COMM_action_refresh_status]
        self.assertTrue(self.job.action_refresh_status())
        # It must not itself mutate the job's own state -- that's
        # _auto_refresh_status()'s job (already covered separately).
        self.assertEqual(self.job.state, "pending")

    def test_stale_pending_job_is_failed_with_a_reason_and_fresh_ones_are_not(self):
        # Tests [@ANCHOR: backup_management:COMM_fail_stale_pending_jobs]
        # Tests [@ANCHOR: backup_management:COMM_auto_refresh_status]
        Job = self.env["backup.job"]
        old = Job.create({"config_id": self.config.id, "job_type": "kopia", "state": "pending"})
        processing = Job.create({"config_id": self.config.id, "job_type": "kopia", "state": "processing"})
        # create_date is set by the ORM; age the rows through SQL (test transaction only).
        self.env.cr.execute(
            "UPDATE backup_job SET create_date = now() at time zone 'utc' - interval '7 hours' WHERE id IN %s",
            (tuple((old | processing).ids),),
        )
        self.env.invalidate_all()
        Job._auto_refresh_status()
        self.assertEqual(old.state, "failed")
        self.assertIn("NOT run", old.output_log)
        self.assertEqual(self.job.state, "pending", "a job created just now must stay pending")
        # A job a worker already picked up is the processing timeout's business, not this one's.
        self.assertEqual(processing.state, "processing")

    def test_abandoned_backup_job_with_a_snapshot_is_done(self):
        # Tests [@ANCHOR: backup_management:abandoned_job_snapshot]
        # Tests [@ANCHOR: backup_management:COMM_auto_refresh_status]
        # [@ANCHOR: backup_management:test_abandoned_backup_job_with_a_snapshot_is_done]
        # The worker acknowledges a pgbackrest backup before the wait, so a restart during it loses the result of a backup
        # that succeeded. When the snapshot is recorded the job is done; without one (or only a partial one) it is failed.
        Job = self.env["backup.job"]
        config = self.env["backup.config"].create(
            {"name": "Abandoned Job Config", "engine": "pgbackrest", "target_path": "abandoned_job"}
        )
        made = Job.create({"config_id": config.id, "job_type": "pgbackrest", "action": "pgbackrest", "state": "processing"})
        none = Job.create({"config_id": self.config.id, "job_type": "kopia", "action": "kopia", "state": "processing"})
        partial = Job.create({"config_id": self.config.id, "job_type": "kopia", "action": "kopia", "state": "processing"})
        sync = Job.create({"config_id": config.id, "job_type": "pgbackrest", "action": "sync_snapshots", "state": "processing"})
        self.env["backup.snapshot"].create(
            {"config_id": config.id, "snapshot_id": "20261129-131339F", "status": "completed",
             "start_time": fields.Datetime.now()}
        )
        self.env["backup.snapshot"].create(
            {"config_id": self.config.id, "snapshot_id": "partial_one", "status": "partial",
             "start_time": fields.Datetime.now()}
        )
        self.env.flush_all()  # a pending computed-field flush would otherwise rewrite write_date
        self.env.cr.execute(
            "UPDATE backup_job SET write_date = now() at time zone 'utc' - interval '7 hours', "
            "create_date = now() at time zone 'utc' - interval '8 hours' WHERE id IN %s",
            (tuple((made | none | partial | sync).ids),),
        )
        self.env.invalidate_all()
        Job._auto_refresh_status()
        self.assertEqual(made.state, "done")
        self.assertIn("snapshot is recorded", made.output_log)
        self.assertEqual(none.state, "failed")
        self.assertEqual(partial.state, "failed", "a partial snapshot is not a successful backup")
        self.assertEqual(sync.state, "failed", "only a backup job is judged by a snapshot")

    def test_a_backup_running_longer_than_two_hours_is_not_failed(self):
        # Tests [@ANCHOR: backup_management:COMM_auto_refresh_status]
        # A pgbackrest backup writes nothing to its job while the sidecar runs (92 minutes and growing; the worker waits up
        # to 4 h 10 min): three silent hours is a healthy backup, six is an abandoned job.
        Job = self.env["backup.job"]
        running = Job.create({"config_id": self.config.id, "job_type": "pgbackrest", "state": "processing"})
        lost = Job.create({"config_id": self.config.id, "job_type": "pgbackrest", "state": "processing"})
        self.env.flush_all()  # a pending computed-field flush would otherwise rewrite write_date
        for job, hours in ((running, 3), (lost, 6)):
            self.env.cr.execute(
                "UPDATE backup_job SET write_date = now() at time zone 'utc' - make_interval(hours => %s) WHERE id = %s",
                (hours, job.id),
            )
        self.env.invalidate_all()
        Job._auto_refresh_status()
        self.assertEqual(running.state, "processing")
        self.assertEqual(lost.state, "failed")
