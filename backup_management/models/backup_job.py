# -*- coding: utf-8 -*-
# Copyright © Bruce Perens K6BP. All Rights Reserved.
# SPDX-License-Identifier: AGPL-3.0-or-later
import datetime
import logging
from odoo import _, api, models, fields
from odoo.exceptions import ValidationError
from odoo.addons.zero_sudo import public_rpc

_logger = logging.getLogger(__name__)


# [@ANCHOR: backup_management_backup_job_backup_job]
class BackupJob(models.Model):
    _name = "backup.job"
    _description = "Asynchronous Backup Job"
    name = fields.Char(string="Name", default=lambda self: self._description)
    _order = "create_date desc"

    config_id = fields.Many2one(
        "backup.config",
        string="Configuration",
        # History is kept when the configuration is deleted (Bruce, 2026-11-16); website_id and
        # company_id are stored copies, so the record stays scoped to its tenant.
        ondelete="set null",
        index=True,
    )
    # Stored copies of the configuration's website and company that a configuration delete does not clear
    # (a stored related field would be), so the kept record stays in its tenant.
    website_id = fields.Many2one("website", string="Website", compute="_compute_tenant", store=True)
    company_id = fields.Many2one("res.company", string="Company", compute="_compute_tenant", store=True)
    # [@ANCHOR: backup_management:job_compute_tenant]
    # Verified by [@ANCHOR: backup_management:test_history_survives_config_delete]
    @api.depends("config_id.website_id", "config_id.company_id")
    def _compute_tenant(self):
        for rec in self:
            if rec.config_id:
                rec.website_id = rec.config_id.website_id
                rec.company_id = rec.config_id.company_id

    job_type = fields.Selection(
        [("kopia", "Kopia"), ("pgbackrest", "pgBackRest")],
        string="Job Type",
        required=True,
    )
    state = fields.Selection(
        [
            ("pending", "Pending"),
            ("processing", "Processing"),
            ("done", "Done"),
            ("failed", "Failed"),
        ],
        string="State",
        default="pending",
        required=True,
    )
    action = fields.Char(
        string="Action",
        help="What the job does: kopia or pgbackrest for a backup, otherwise sync_snapshots, kopia_policy, restore_drill, "
        "restore. Empty on jobs made before this field existed.",
    )
    output_log = fields.Text(string="Live Output Log")

    # [@ANCHOR: backup_management:job_report_state]
    # Verified by [@ANCHOR: backup_management:test_job_report_state_sets_only_state_and_log]
    @public_rpc
    def report_state(self, state, output_log=None):
        """What the worker daemon reports about a job: its state (processing, done or failed) and, with the first report, the
        opening line of the log. The daemon's key may call this and nothing wider than it, so it cannot write any other field. A done or failed job
        stays as it is: a redelivered message or a second daemon cannot reopen or flip it."""
        if state not in ("processing", "done", "failed"):
            raise ValidationError(_("A worker may report a job as processing, done or failed, not %s.", state))
        for job in self:
            if job.state in ("done", "failed") and job.state != state:
                raise ValidationError(_("Job %(id)s is already %(state)s; a report cannot change that.", id=job.id, state=job.state))
        values = {"state": state}
        if output_log is not None:
            values["output_log"] = str(output_log)
        return self.write(values)

    # A runaway command (a kopia run listing millions of files) must not grow the row without bound; the opening of the log
    # is kept and the rest is dropped after the note. 5 MB is far above a normal backup log.
    OUTPUT_LOG_MAX_CHARS = 5_000_000
    OUTPUT_LOG_LIMIT_NOTE = "\n[SYSTEM] Log limit reached; the rest of the output was dropped."

    # [@ANCHOR: backup_management:COMM_append_log]
    @public_rpc
    def append_log(self, text_chunk):
        """Append text delta to the output_log to prevent resending large buffers."""
        for record in self:
            current = record.output_log or ""
            if len(current) >= self.OUTPUT_LOG_MAX_CHARS:
                continue  # the limit note is already there
            current += text_chunk
            if len(current) >= self.OUTPUT_LOG_MAX_CHARS:
                current = current[: self.OUTPUT_LOG_MAX_CHARS] + self.OUTPUT_LOG_LIMIT_NOTE
            record.output_log = current


    # [@ANCHOR: backup_management:COMM_job_dispatch_failed]
    def _mark_dispatch_failed(self):
        """The RabbitMQ send for this job failed after the commit (see
        utils.publish_to_rabbitmq). Only a job still "pending" is touched: a
        worker that already picked it up owns the state from then on."""
        for job in self:
            if job.state != "pending":
                continue
            _logger.error(
                "Backup job %s (config %s) could not be handed to RabbitMQ; marking it failed.",
                job.id, job.config_id.id,
            )
            job.write(
                {
                    "state": "failed",
                    "output_log": (job.output_log or "")
                    + "\n[SYSTEM] Could not hand this job to the backup worker queue "
                    "(RabbitMQ unavailable). It was NOT run. Trigger it again once the queue is back.",
                }
            )

    # How long a job may sit in "pending" before it is written off as never picked up. Jobs are
    # hourly and one runs at a time (prefetch 1); the longest real job, a full pgBackRest backup,
    # takes about 40 minutes, so a healthy job leaves "pending" within the hour.
    PENDING_TIMEOUT_HOURS = 6

    # How long a job may sit in "processing" without a write before it is written off as abandoned. The worker waits up to
    # 4 h 10 min for a pgbackrest backup and writes nothing to the job meanwhile (the full backup of production already takes
    # 92 minutes and grows), so this must exceed that wait: a limit below it marked a healthy running backup failed.
    PROCESSING_TIMEOUT_HOURS = 5

    def _auto_refresh_status(self):
        """
        Cleanup abandoned jobs: those stuck in 'processing' for too long, and those that never
        left 'pending'. This ensures the UI doesn't show them as active forever if a worker dies
        or a queue message is lost.
        """
        # [@ANCHOR: backup_management:COMM_auto_refresh_status]
        self._fail_stale_pending_jobs()
        timeout_limit = fields.Datetime.now() - datetime.timedelta(hours=self.PROCESSING_TIMEOUT_HOURS)
        abandoned_jobs = self.env["backup.job"].search(
            [
                ("state", "=", "processing"),
                ("write_date", "<", timeout_limit),
            ],
            limit=1000
        )
        for job in abandoned_jobs:
            if job._backup_snapshot_exists():
                job.write(
                    {
                        "state": "done",
                        "output_log": (job.output_log or "")
                        + "\n[SYSTEM] The worker never reported this job's result (it restarted, or Odoo was "
                        "unreachable when the backup finished), but its snapshot is recorded: the backup succeeded.",
                    }
                )
                continue
            timeout_msg = f"\n[SYSTEM] Job timed out after {self.PROCESSING_TIMEOUT_HOURS} hours of inactivity."
            job.write(
                {
                    "state": "failed",
                    "output_log": (job.output_log or "") + timeout_msg,
                }
            )

    # [@ANCHOR: backup_management:abandoned_job_snapshot]
    def _backup_snapshot_exists(self):
        """True when this backup job made a snapshot: a complete one of its configuration that started after the job was
        queued. A full backup acknowledges its queue message before the long wait, so a worker restart (or Odoo being
        unreachable at the end) loses the result of a backup that succeeded; the hourly sync records the snapshot anyway."""
        self.ensure_one()
        if self.action not in ("kopia", "pgbackrest") or not self.config_id:
            return False
        # The service account has no access to backup.snapshot (cron_sync_all_backups reads it the same way).
        self.env.cr.execute(
            """
            SELECT 1 FROM backup_snapshot
            WHERE config_id = %s AND start_time >= %s AND status IS DISTINCT FROM 'partial'
            LIMIT 1
            """,
            (self.config_id.id, self.create_date),
        )  # audit-ignore-sql: Tested by [@ANCHOR: backup_management:test_abandoned_backup_job_with_a_snapshot_is_done]
        return bool(self.env.cr.fetchone())

    # [@ANCHOR: backup_management:COMM_fail_stale_pending_jobs]
    def _fail_stale_pending_jobs(self):
        """
        Mark jobs still 'pending' after PENDING_TIMEOUT_HOURS as failed, with the reason in the log.

        Jobs can read "Queued in RabbitMQ..." indefinitely: one consumed while the worker's Odoo
        API key was rejected (HTTP 401) can be neither marked "processing" nor reported as failed
        by the worker, which acks it; a job whose message is gone from the queue never reaches the
        worker at all. Nothing else moves such a job out of 'pending', and the worker only ever
        updates a job it receives. This is the Odoo-side backstop.
        A job a worker did pick up is 'processing' and is not touched here.
        """
        limit = fields.Datetime.now() - datetime.timedelta(hours=self.PENDING_TIMEOUT_HOURS)
        stale = self.env["backup.job"].search(
            [("state", "=", "pending"), ("create_date", "<", limit)], limit=1000
        )
        for job in stale:
            _logger.warning(
                "Backup job %s (config %s) was still pending after %s hours; marking it failed.",
                job.id, job.config_id.id, self.PENDING_TIMEOUT_HOURS,
            )
            job.write(
                {
                    "state": "failed",
                    "output_log": (job.output_log or "")
                    + "\n[SYSTEM] No backup worker picked this job up within "
                    f"{self.PENDING_TIMEOUT_HOURS} hours (the queue message was lost, or the worker "
                    "could not reach Odoo). It was NOT run. Trigger it again.",
                }
            )
        return len(stale)

    # [@ANCHOR: backup_management:COMM_action_refresh_status]
    @public_rpc
    def action_refresh_status(self):
        """
        Manually trigger a status refresh.
        In this implementation, it's a no-op that just returns True to allow the UI to refresh.
        """
        return True
