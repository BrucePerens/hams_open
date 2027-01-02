# -*- coding: utf-8 -*-
# Copyright © Bruce Perens K6BP. All Rights Reserved.
# SPDX-License-Identifier: AGPL-3.0-or-later
import logging
import json
import os
import datetime
import shutil
import re
from odoo import models, fields, api, _
from odoo.exceptions import UserError, AccessError, ValidationError
from .utils import validate_backup_path, publish_to_rabbitmq

from cryptography.fernet import Fernet, InvalidToken
from odoo.addons.zero_sudo import public_rpc
from odoo.addons.zero_sudo.models.module_secrets import backup_key_from_store


# [@ANCHOR: backup_management:kopia_start_time_utc]
def _kopia_start_time_utc(value):
    """kopia's RFC 3339 startTime (host offset, nanoseconds) as a naive UTC 'YYYY-MM-DD HH:MM:SS', or None."""
    if not value:
        return None
    match = re.match(r"^(\d{4}-\d\d-\d\d[T ]\d\d:\d\d:\d\d)(?:\.\d+)?(Z|[+-]\d\d:?\d\d)?$", value)
    if not match:
        return None
    parsed = datetime.datetime.fromisoformat(match.group(1))
    zone = match.group(2)
    if zone and zone != "Z":
        sign = -1 if zone[0] == "-" else 1
        digits = zone[1:].replace(":", "")
        parsed -= sign * datetime.timedelta(hours=int(digits[:2]), minutes=int(digits[2:]))
    return parsed.strftime("%Y-%m-%d %H:%M:%S")


# [@ANCHOR: backup_management_backup_config_backup_config]
class BackupConfig(models.Model):
    _name = "backup.config"
    _description = "Backup Configuration"
    _inherit = ["mail.thread"]

    name = fields.Char(string="Name", required=True)
    website_id = fields.Many2one("website", string="Website")
    company_id = fields.Many2one(
        "res.company", string="Company", default=lambda self: self.env.company
    )
    engine = fields.Selection(
        [("kopia", "Kopia"), ("pgbackrest", "pgBackRest")], required=True
    )
    target_path = fields.Char(
        string="Target / Stanza",
        required=True,
        help="Repository path for Kopia, or Stanza name for pgBackRest.",
    )
    minimum_size_mb = fields.Integer(
        string="Minimum Size (MB)",
        default=0,
        help="Triggers a Pager Duty alert if a new snapshot is smaller than this.",
    )

    # Field-level groups= on the five secret-bearing fields below name BOTH the
    # human admin group and the backup service account's own group: the worker
    # daemon (daemon/main.py, authenticated as user_backup_service_internal)
    # and _publish_to_worker() below both have to read these to build the job
    # payload, and that account no longer holds group_backup_admin (see
    # security/security.xml).
    _SECRET_FIELD_GROUPS = (
        "backup_management.group_backup_admin,"
        "backup_management.group_backup_service_account"
    )

    kopia_password_crypt = fields.Char(
        string="Encrypted Kopia Password", groups=_SECRET_FIELD_GROUPS
    )
    kopia_password = fields.Char(
        string="Kopia Password",
        compute="_compute_kopia_password",
        inverse="_inverse_kopia_password",
        groups=_SECRET_FIELD_GROUPS,
    )

    storage_type = fields.Selection(
        [("local", "Local Directory"), ("s3", "AWS S3"), ("b2", "Backblaze B2")],
        default="local",
        string="Storage Type",
        required=True,
    )
    bucket_name = fields.Char(string="Bucket Name")
    endpoint_url = fields.Char(string="Endpoint URL")
    region = fields.Char(
        string="Region",
        help="S3 region for the pgBackRest repository (e.g. 'eu-central-1'). "
        "Optional -- AWS S3 and Backblaze B2 both tolerate the daemon's own "
        "'us-east-1' placeholder default, but a strict S3-compatible "
        "provider that enforces SigV4 region/endpoint agreement needs the "
        "real region set here.",
    )
    pgbackrest_repo = fields.Integer(
        string="pgBackRest Repository Number",
        default=0,
        help="0 (default): the daemon describes repository 1 from the storage fields "
        "above. A number N from 1 up: use repositoryN as defined in "
        "/etc/pgbackrest/pgbackrest.conf on the database host (backups and snapshot "
        "listings run with --repo=N). Use this for an encrypted repository, whose "
        "passphrase belongs only in that file and is never stored in Odoo. Required "
        "by pgBackRest for backups when more than one repository is configured.",
    )
    access_key = fields.Char(string="Access Key", groups=_SECRET_FIELD_GROUPS)
    secret_key_crypt = fields.Char(
        string="Encrypted Secret Key", groups=_SECRET_FIELD_GROUPS
    )
    secret_key = fields.Char(
        string="Secret Key",
        compute="_compute_secret_key",
        inverse="_inverse_secret_key",
        groups=_SECRET_FIELD_GROUPS,
    )

    keep_daily = fields.Integer(string="Keep Daily", default=7)
    keep_weekly = fields.Integer(string="Keep Weekly", default=4)
    keep_monthly = fields.Integer(string="Keep Monthly", default=6)
    full_backup_interval_days = fields.Integer(
        string="Full Backup Every (Days)",
        default=1,
        help="pgBackRest only. 1: every run takes a full backup. N above 1: a full backup when the newest full is N days "
        "old (or there is none), an incremental backup otherwise.",
    )
    retention_by_days = fields.Boolean(
        string="Keep Daily Is a Number of Days",
        help="pgBackRest only. Off: Keep Daily is the number of full backups kept. On: Keep Daily is a number of days, and "
        "every backup of the last that many days stays restorable (pgBackRest time-based retention).",
    )
    exclude_patterns = fields.Text(
        string="Exclude Patterns (.kopiaignore)", help="One pattern per line."
    )

    restore_drill_script = fields.Char(
        string="Automated Restore Drill Script",
        help="Absolute path to a shell script that performs a test restore and data validation.",
    )
    last_drill_time = fields.Datetime(string="Last Successful Drill", readonly=True)

    snapshot_ids = fields.One2many("backup.snapshot", "config_id", string="Snapshots")


    _name_uniq_msg = """The backup configuration name must be unique!"""
    _name_uniq = models.Constraint("UNIQUE(name)", _name_uniq_msg)
    # [@ANCHOR: backup_management:backup_config_target_uniq]
    # Verified by [@ANCHOR: backup_management:test_target_unique_per_repo]
    _target_uniq_msg = """The target path must be unique per engine and pgBackRest repository!"""
    _target_uniq = models.Constraint("UNIQUE(engine, target_path, pgbackrest_repo)", _target_uniq_msg)
    _name_not_empty_msg = """The configuration name cannot be empty."""
    _name_not_empty = models.Constraint("CHECK(LENGTH(TRIM(name)) > 0)", _name_not_empty_msg)
    _target_empty_msg = """The target path cannot be empty."""
    _target_path_not_empty = models.Constraint("CHECK(LENGTH(TRIM(target_path)) > 0)", _target_empty_msg)
    _retention_pos_msg = """Retention values cannot be negative."""
    _retention_positive = models.Constraint("CHECK(keep_daily >= 0 AND keep_weekly >= 0 AND keep_monthly >= 0)", _retention_pos_msg)
    _pgbackrest_repo_range_msg = """The pgBackRest repository number must be between 0 and 256."""
    _pgbackrest_repo_range = models.Constraint(
        "CHECK(pgbackrest_repo >= 0 AND pgbackrest_repo <= 256)", _pgbackrest_repo_range_msg
    )
    _full_interval_msg = """The full backup interval must be at least 1 day."""
    _full_interval_positive = models.Constraint("CHECK(full_backup_interval_days >= 1)", _full_interval_msg)
    _min_size_pos_msg = """Minimum size threshold cannot be negative."""
    _min_size_positive = models.Constraint("CHECK(minimum_size_mb >= 0)", _min_size_pos_msg)

    # [@ANCHOR: backup_management:get_fernet]
    def _get_fernet(self):
        # Group `backup` listed: the store only (SecretNotFound when it lacks the key), never the environment.
        key = backup_key_from_store() or os.environ.get("ODOO_BACKUP_CRYPTO_KEY") or os.environ.get("HAMS_CRYPTO_KEY")  # burn-ignore-env: # Tested by [@ANCHOR: backup_management:COMM_test_env_key]  # fmt: skip
        if not key:
            return None
        # The host key is standard base64 (provisioning); cryptography 51 takes the URL-safe alphabet only. Same bytes.
        return Fernet(key.replace("+", "-").replace("/", "_").encode("utf-8"))

    # [@ANCHOR: backup_management:COMM_crypt_field]
    def _crypt_field(self, value, decrypt=False):
        f = self._get_fernet()
        if not f:
            if decrypt or not value:
                # Reading back an existing secret with no key configured, or
                # nothing to encrypt at all -- nothing new to warn about.
                return False
            # Do not fall through to the shared "not f or not value: return
            # False" branch below: that would silently discard the admin's
            # typed plaintext (Kopia password / S3-B2 secret key) with zero
            # indication -- the field would appear saved in the UI, but
            # kopia_password_crypt/secret_key_crypt would be written as False.
            # Fail loudly instead, per this project's fail-fast philosophy: a credential
            # that looks saved but silently wasn't is a data-durability and
            # confidentiality risk (e.g. a Kopia repo silently created with
            # no password), not just a UX papercut.
            raise UserError(
                _(
                    "Cannot save this credential: no backup encryption key is "
                    "configured on the server (ODOO_BACKUP_CRYPTO_KEY / "
                    "HAMS_CRYPTO_KEY). Contact your administrator before "
                    "entering secrets here."
                )
            )
        if not value:
            return False
        try:
            if decrypt:
                return f.decrypt(value.encode("utf-8")).decode("utf-8")
            else:
                return f.encrypt(value.encode("utf-8")).decode("utf-8")
        except (ValueError, InvalidToken) as e:
            # Fernet.decrypt's real failure mode for a wrong/rotated key or
            # corrupted ciphertext is cryptography.fernet.InvalidToken, which
            # subclasses Exception directly, NOT ValueError -- catching only
            # ValueError would let a bad decrypt crash the whole record read
            # instead of degrading to the "***ERROR***" placeholder this
            # except clause exists to show. ValueError is caught too: a
            # malformed (non-base64) stored value still raises binascii.Error,
            # which does subclass ValueError.
            logging.getLogger(__name__).warning("Encryption/Decryption error: %s", e)
            return "***ERROR***" if decrypt else False

    # [@ANCHOR: backup_management:COMM_compute_encrypted_field]
    def _compute_encrypted_field(self, plain_field, crypt_field):
        for rec in self:
            setattr(rec, plain_field, rec._crypt_field(getattr(rec, crypt_field), decrypt=True))

    # [@ANCHOR: backup_management:COMM_inverse_encrypted_field]
    def _inverse_encrypted_field(self, plain_field, crypt_field):
        for rec in self:
            setattr(rec, crypt_field, rec._crypt_field(getattr(rec, plain_field)))

    # [@ANCHOR: backup_management:COMM_compute_kopia_password]
    @api.depends("kopia_password_crypt")
    def _compute_kopia_password(self):
        self._compute_encrypted_field("kopia_password", "kopia_password_crypt")

    # [@ANCHOR: backup_management:COMM_inverse_kopia_password]
    def _inverse_kopia_password(self):
        self._inverse_encrypted_field("kopia_password", "kopia_password_crypt")

    # [@ANCHOR: backup_management:COMM_compute_secret_key]
    @api.depends("secret_key_crypt")
    def _compute_secret_key(self):
        self._compute_encrypted_field("secret_key", "secret_key_crypt")

    # [@ANCHOR: backup_management:COMM_inverse_secret_key]
    def _inverse_secret_key(self):
        self._inverse_encrypted_field("secret_key", "secret_key_crypt")

    # [@ANCHOR: backup_management:COMM_check_security_paths]
    @api.constrains("target_path", "restore_drill_script", "engine", "storage_type")
    def _check_security_paths(self):
        for rec in self:
            if rec.engine == "kopia" and rec.storage_type == "local":
                validate_backup_path(rec.target_path)

            if rec.engine == "pgbackrest":
                # pgBackRest target_path is a stanza name, not a direct path.
                # Strictly allow only alphanumeric and underscores for stanza names.
                if not rec.target_path or not re.match(
                    r"^[a-zA-Z0-9_]+\Z", rec.target_path
                ):
                    raise ValidationError(
                        _(
                            "Invalid pgBackRest stanza name: %s. Use only alphanumeric characters and underscores."
                        )
                        % rec.target_path
                    )

            if rec.restore_drill_script:
                validate_backup_path(rec.restore_drill_script)

    # [@ANCHOR: backup_management:get_executable]
    def _get_executable(self, engine):
        """
        Retrieves the path to the backup engine binary.
        If Kopia is missing, it attempts to download it via binary_downloader.
        """
        cmd_path = shutil.which(engine)
        if cmd_path:
            return cmd_path

        if engine == "pgbackrest":
            raise UserError(
                _(
                    "pgBackRest is missing. It requires OS-level PostgreSQL dependencies and must be installed via your package manager (e.g., 'sudo apt-get install pgbackrest')."
                )
            )

        if engine == "kopia":
            msg_body = _(
                "Kopia binary not found. Deferring to central generalized downloader..."
            )
            # Use Service ID for security & audit trails
            svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
                "backup_management.user_backup_service_internal"
            )
            self.with_user(svc_uid).message_post(body=msg_body)  # audit-ignore-mail: Tested by [@ANCHOR: backup_management:COMM_test_kopia_auto_download]  # fmt: skip

            # Binary manifestation is centralized in binary_downloader
            bin_path = (
                self.env["binary.manifest"]
                .with_user(svc_uid)
                .with_context(active_test=False)
                .ensure_executable("kopia")
            )

            msg_body = _("Kopia successfully installed to %s") % bin_path
            self.with_user(svc_uid).message_post(body=msg_body)  # audit-ignore-mail: Tested by [@ANCHOR: backup_management:COMM_test_kopia_auto_download]  # fmt: skip
            return bin_path

        raise UserError(_("Unknown engine: %s") % engine)

    # [@ANCHOR: backup_management:pgbackrest_backup_type]
    # Verified by [@ANCHOR: backup_management:test_full_every_n_days_incremental_otherwise]
    def _pgbackrest_backup_type(self, now):
        """"full" or "incr" for a pgBackRest backup queued at `now`. The newest full is read from the synced snapshot list
        (a full's label ends in "F"), so a full that failed or was missed is taken by the next run. 12 hours of slack keep a
        full that started a few minutes after the daily run from slipping to the day after the interval."""
        self.ensure_one()
        if self.full_backup_interval_days <= 1:
            return "full"
        newest = self.env["backup.snapshot"].search(
            [("config_id", "=", self.id), ("snapshot_id", "=like", "%F"), ("start_time", "!=", False)],
            order="start_time desc",
            limit=1,
        )
        due = datetime.timedelta(days=self.full_backup_interval_days, hours=-12)
        return "incr" if newest and now - newest.start_time < due else "full"

    # [@ANCHOR: backup_management:COMM_publish_to_worker]
    def _publish_to_worker(self, engine, payload_extra=None):
        """
        Internal helper to offload tasks to the RabbitMQ Bastion.
        """
        # Two legitimate callers, not one: a human Backup Administrator clicking
        # an action_* button, and user_backup_service_internal itself, which
        # reaches here from cron_sync_all_backups() (data/cron.xml runs that
        # cron as the service account) via action_sync_snapshots() and
        # _execute_restore_drill(). The service account used to pass this gate
        # only because it ALSO held group_backup_admin; it now holds only its
        # own group, so that group is named here explicitly -- the set of actors
        # allowed through is the human admins plus this service account.
        if not self.env.su and not self.env.user.has_groups(
            "backup_management.group_backup_admin,"
            "backup_management.group_backup_service_account"
        ):
            raise AccessError(
                _("Only Backup Administrators can trigger backup operations.")
            )

        svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
            "backup_management.user_backup_service_internal"
        )
        jobs = self.env["backup.job"]
        created_jobs = []

        # _crypt_field reads a credential it cannot decrypt (key changed or lost, damaged
        # ciphertext) as the "***ERROR***" placeholder. Refuse before any job exists rather than
        # hand the worker the placeholder as a password. Only refuses; no key is touched.
        for rec in self:
            for fname in ("secret_key", "kopia_password"):
                if rec[fname] == "***ERROR***":
                    raise UserError(
                        _(
                            "Backup configuration '%(name)s': the stored %(field)s cannot be decrypted "
                            "with the current backup encryption key. Nothing was queued.",
                            name=rec.name,
                            field=rec._fields[fname].string or fname,
                        )
                    )

        for rec in self:
            if rec.engine == "kopia" and rec.storage_type == "local":
                validate_backup_path(rec.target_path)
            # A refusal between creating the job and handing it over must take the job with it: the cron catches the
            # refusal and commits, and a "pending" job nobody will ever publish makes the scheduler skip this config.
            with self.env.cr.savepoint():
                # Do NOT .with_company() to rec.company_id here.
                # user_backup_service_internal's own
                # real company_ids (security.xml) is [main_company] only, same
                # as every other service account in this codebase -- .with_company()
                # to any other company raises AccessError immediately from
                # Environment.companies's own getter (odoo/orm/environments.py),
                # before any query runs, since that check is against the acting
                # user's REAL company membership and is completely unaffected by
                # ir.rule permissiveness. Doing so would make every backup/restore/
                # policy action on a non-main-company config crash outright. company_id
                # on backup.job is a related(store=True) field computed from
                # config_id.company_id regardless of env.company, so no
                # .with_company() is needed to get it right; cross-tenant read
                # access for this service account is instead granted by the
                # new rule_backup_*_multi_tenant_svc ir.rules (security.xml).
                job = jobs.with_user(svc_uid).create(
                    {
                        "config_id": rec.id,
                        "website_id": rec.website_id.id,
                        "job_type": (
                            rec.engine if engine != "restore_cmd" else "kopia"
                        ),  # map restore_cmd to engine for UI
                        "action": engine,
                        "state": "pending",
                        "output_log": "Queued in RabbitMQ...",
                    }
                )
                created_jobs.append(job)

                payload_dict = {
                    "job_id": job.id,
                    "config_id": rec.id,
                    "engine": engine,
                    # rec.engine (kopia/pgbackrest) is this config's own storage
                    # engine; "engine" above is the *action* being requested
                    # (e.g. "sync_snapshots", "kopia_policy") and isn't the same
                    # thing -- kept under a distinct key so the daemon can tell
                    # them apart instead of a "sync_snapshots" job accidentally
                    # reading its own action name where it needs the storage
                    # engine.
                    "config_engine": rec.engine,
                    "target_path": rec.target_path,
                    "svc_uid": self.env.uid,
                    "website_id": rec.website_id.id,
                    "storage_type": rec.storage_type,
                    "bucket_name": rec.bucket_name,
                    "endpoint_url": rec.endpoint_url,
                    "region": rec.region,
                    "pgbackrest_repo": rec.pgbackrest_repo or 0,
                    "access_key": rec.access_key,
                    "secret_key": rec.secret_key,
                    "kopia_password": rec.kopia_password,
                    "exclude_patterns": rec.exclude_patterns,
                    "keep_daily": rec.keep_daily,
                    "keep_weekly": rec.keep_weekly,
                    "keep_monthly": rec.keep_monthly,
                    "retention_by_days": rec.retention_by_days,
                }
                if engine == "pgbackrest":
                    payload_dict["backup_type"] = rec._pgbackrest_backup_type(fields.Datetime.now())
                if payload_extra:
                    payload_dict.update(payload_extra)

                payload = json.dumps(payload_dict)

                def publish_task(msg=payload, job_id=job.id):
                    publish_to_rabbitmq(self.env, msg, job_id=job_id, svc_uid=svc_uid)

                self.env.cr.postcommit.add(publish_task)

        if len(created_jobs) == 1:
            return {
                "type": "ir.actions.act_window",
                "res_model": "backup.job",
                "res_id": created_jobs[0].id,
                "view_mode": "form",
                "target": "current",
            }
        return True

    @public_rpc
    def action_trigger_backup(self):
        # [@ANCHOR: backup_management:COMM_backup_trigger_execution]

        # Verified by [@ANCHOR: backup_management:COMM_test_backup_orchestration]
        # Implements ADR-0071: Asynchronous Bastion Pattern
        # Use Service ID for security & audit trails (moved to _publish_to_worker)
        res = True
        for rec in self:
            action = rec._publish_to_worker(rec.engine)
            if isinstance(action, dict) and len(self) == 1:
                res = action
        return res

    @public_rpc
    def action_apply_policies(self):
        # [@ANCHOR: backup_management:COMM_backup_apply_policies]
        res = True
        # Verified by [@ANCHOR: backup_management:COMM_test_apply_policies]
        # Use Service ID for security & audit trails (moved to _publish_to_worker)
        for rec in self:
            # Policies are a Kopia-only concept -- the daemon's kopia_policy branch
            # always builds a `kopia policy set` command regardless of config_engine,
            # so applying this to a pgbackrest config would queue an always-failing
            # no-op against the wrong tool (harmless, just confusing -- see
            # docs/bug_hunt_claims/hams_open/backup_management/models/backup_config/claims/
            # action_apply_policies.md).
            if rec.engine != "kopia":
                continue
            action = rec._publish_to_worker("kopia_policy")
            if isinstance(action, dict) and len(self) == 1:
                res = action
        return res

    @public_rpc
    def action_test_connection(self):
        """
        Triggers a connection test for Kopia or pgBackRest.
        For Kopia, it tries to list snapshots. For pgBackRest, it runs 'info'.
        """
        # [@ANCHOR: backup_management:COMM_action_test_connection]

        # Verified by [@ANCHOR: backup_management:COMM_test_backup_orchestration]
        for rec in self:
            rec.action_sync_snapshots()
        return {
            "type": "ir.actions.client",
            "tag": "display_notification",
            "params": {
                "title": _("Connection Test Triggered"),
                "message": _(
                    "The connection test has been offloaded to the background worker. Please check the Active Jobs or Snapshots in a few moments."
                ),
                "sticky": False,
            },
        }

    @public_rpc
    def action_view_latest_job(self):
        # [@ANCHOR: backup_management:COMM_action_view_latest_job]

        # Verified by [@ANCHOR: backup_management:COMM_test_backup_view]
        self.ensure_one()
        job = self.env["backup.job"].search([("config_id", "=", self.id)], limit=1)
        if not job:
            raise UserError(_("No jobs found for this configuration."))
        return {
            "type": "ir.actions.act_window",
            "res_model": "backup.job",
            "res_id": job.id,
            "view_mode": "form",
            "target": "current",
        }

    @public_rpc
    def action_sync_snapshots(self):
        # [@ANCHOR: UX_BACKUP_SYNC]

        # [@ANCHOR: backup_management:COMM_backup_sync_kopia]

        # [@ANCHOR: backup_management:COMM_backup_sync_pgbackrest]

        # Verified by [@ANCHOR: backup_management:COMM_test_backup_cron]
        # Use Service ID for security & audit trails (moved to _publish_to_worker)
        for rec in self:
            rec._publish_to_worker("sync_snapshots")
        return True

    # [@ANCHOR: backup_management:COMM_execute_restore_drill]
    def _execute_restore_drill(self):
        """
        Pushes a restore_drill job to RabbitMQ.
        """
        self.ensure_one()
        if self.restore_drill_script:
            validate_backup_path(self.restore_drill_script)
        # Use Service ID for security & audit trails (moved to _publish_to_worker)
        return self._publish_to_worker(
            "restore_drill", {"script": self.restore_drill_script}
        )

    # [@ANCHOR: backup_management:config_record_drill_time]
    # Verified by [@ANCHOR: backup_management:test_record_drill_time_sets_only_the_drill_time]
    @public_rpc
    def record_drill_time(self):
        """The worker daemon's report that a restore drill succeeded: sets last_drill_time to now and nothing else, so the
        daemon's key needs no general write on a configuration (target, storage endpoint, drill script)."""
        return self.write({"last_drill_time": fields.Datetime.now()})

    @public_rpc
    def report_backup_failure(self, message, health=False):
        # [@ANCHOR: backup_management:COMM_backup_pager_synergy]
        # `health` is the hourly cron's own condition report (stale snapshot, failing jobs). It has its own incident
        # source so cron_sync_all_backups can resolve it when the condition ends; the worker's one-off failure reports
        # keep "Backup Manager: <name>".

        # Verified by [@ANCHOR: backup_management:COMM_test_backup_cron]

        # Verified by [@ANCHOR: test_trigger_kopia_and_pgbackrest]
        try:
            Incident = self.env["pager.incident"]
            pager_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
                "pager_duty.user_pager_service_internal"
            )
            Incident.with_user(pager_uid).report_incident(
                {
                    "source": self._incident_source(health),
                    "severity": "critical",
                    "description": message,
                }
            )
        except Exception as e:  # audit-ignore-catch-all: report_incident's real exception surface is pager_duty's own (Redis errors, ORM validation errors, etc.) and not fully enumerable from here -- the documented invariant is "never let alerting failure block the audit trail" below, which a narrower except tuple silently violated for any exception type it didn't happen to name.
            logging.getLogger(__name__).warning("An error occurred: %s", e)

        svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
            "backup_management.user_backup_service_internal"
        )
        self.with_user(svc_uid).message_post(
            body=message
        )  # audit-ignore-mail: Tested by [@ANCHOR: backup_management:COMM_backup_pager_synergy]  # fmt: skip

    def _incident_source(self, health=False):
        # [@ANCHOR: backup_management:incident_source]
        return f"{'Backup Health' if health else 'Backup Manager'}: {self.name}"

    def _resolve_backup_health(self):
        """Resolves the open (or acknowledged) health incident of this configuration once its conditions are gone, so the
        next stale or failing run raises a new incident that pages, instead of being counted into an old acknowledged one."""
        # [@ANCHOR: backup_management:resolve_backup_health]
        try:
            pager_uid = self.env["zero_sudo.security.utils"]._get_service_uid("pager_duty.user_pager_service_internal")
            self.env["pager.incident"].with_user(pager_uid).auto_resolve_incidents(self._incident_source(True))
        except Exception as e:  # audit-ignore-catch-all: a pager fault must not stop the sync, stale checks and drills of the other configurations  # fmt: skip
            logging.getLogger(__name__).warning("Could not resolve the backup health incident of %s: %s", self.name, e)

    @public_rpc
    @api.model
    def get_board_data(self):
        # [@ANCHOR: backup_management:COMM_backup_board_data]

        # Verified by [@ANCHOR: backup_management:COMM_test_backup_view]
        domain = []
        if self.env.context.get("website_id"):
            domain = [
                "|",
                ("website_id", "=", False),
                ("website_id", "=", self.env.context.get("website_id")),
            ]
        configs = self.search_read(domain, ["name", "engine", "target_path"], limit=10000)
        now = fields.Datetime.now()
        
        if not configs:
            return []
            
        config_ids = [c["id"] for c in configs]

        latest_snaps = self.env["backup.latest.snapshot.view"].search_read(
            [("config_id", "in", config_ids)], ["config_id", "snapshot_id", "start_time", "size_bytes", "status"], limit=len(config_ids)
        )
        snap_map = {s["config_id"][0]: s for s in latest_snaps if s.get("config_id")}

        job_map = {}
        if configs:
            self.env.cr.execute("""
                SELECT DISTINCT ON (config_id) id
                FROM backup_job
                WHERE config_id IN %s
                ORDER BY config_id, create_date DESC
            """, (tuple(config_ids),))  # audit-ignore-sql: Tested by [@ANCHOR: backup_management:COMM_test_backup_view]  # fmt: skip
            latest_job_ids = [row[0] for row in self.env.cr.fetchall()]
            if latest_job_ids:
                jobs = self.env["backup.job"].search_read(
                    [("id", "in", latest_job_ids)],
                    ["config_id", "state", "job_type", "create_date"], limit=len(latest_job_ids)
                )
                job_map = {j["config_id"][0]: j for j in jobs if j.get("config_id")}

        for c in configs:
            snap = snap_map.get(c["id"])
            if snap:
                c["latest_snapshot"] = snap
                if snap.get("start_time"):
                    # Handle string or datetime
                    start_time = snap["start_time"]
                    if isinstance(start_time, str):
                        start_time = fields.Datetime.to_datetime(start_time)
                    delta = (now - start_time).total_seconds()
                else:
                    delta = 999999
                c["is_stale"] = delta > (26 * 60 * 60)
            else:
                c["latest_snapshot"] = False
                c["is_stale"] = True

            c["latest_job"] = job_map.get(c["id"], False)

        return configs

    @public_rpc
    def action_process_snapshot_data(self, data, engine):
        # [@ANCHOR: backup_management:COMM_action_process_snapshot_data]
        #
        # This public wrapper must exist separately from the private
        # _process_snapshot_data below. daemon/main.py's execute_job() calls
        # backup.config.action_process_snapshot_data(...) over the JSON-2 API
        # after every successful sync_snapshots job, and
        # odoo.service.model.get_public_method() unconditionally rejects any
        # RPC method name starting with "_" ("Private methods ... cannot be
        # called remotely"). Without the public name every sync_snapshots job
        # would fail at the ingestion step (loudly -- execute_job's outer
        # except re-flips the job to "failed" and calls report_backup_failure),
        # and no snapshot would ever be recorded into backup_snapshot via the
        # normal daemon-driven flow: the board's "latest snapshot" view, the
        # minimum-size anomaly check below, and the staleness check in
        # cron_sync_all_backups would all silently see an empty/stale snapshot
        # history for every config.
        self.ensure_one()
        return self._process_snapshot_data(data, engine)

    def _process_snapshot_data(self, data, engine):
        # Performance: Use Postgres procedure to reduce round-trips for batch insertion
        # [@ANCHOR: backup_management:COMM_upsert_snapshots_roundtrip_optimization]
        snapshot_list = []
        if engine == "kopia":
            for snap in data:
                sid = snap.get("id")
                if sid:
                    # kopia reports a snapshot's size and its count of unreadable files in rootEntry.summ (there is no
                    # top-level "summary"); a snapshot with failed files is not a complete copy of the source.
                    summ = (snap.get("rootEntry") or {}).get("summ") or {}
                    snapshot_list.append(
                        {
                            "snapshot_id": sid,
                            "start_time": _kopia_start_time_utc(snap.get("startTime")),
                            "size_bytes": summ.get("size", 0),
                            "status": "partial" if summ.get("numFailed", 0) else "completed",
                        }
                    )
        elif engine == "pgbackrest":
            for stanza in data:
                for snap in stanza.get("backup", []):
                    sid = snap.get("label")
                    if sid:
                        ts = snap.get("timestamp", {}).get("start", 0)
                        try:
                            dt = (
                                datetime.datetime.fromtimestamp(
                                    ts,
                                    tz=datetime.timezone.utc,
                                ).strftime("%Y-%m-%d %H:%M:%S")
                                if ts
                                else None
                            )
                        except (OverflowError, OSError, TypeError, ValueError):
                            dt = None  # a start time outside the supported years is no time at all
                        snapshot_list.append(
                            {
                                "snapshot_id": sid,
                                "start_time": dt,
                                "size_bytes": snap.get("info", {}).get("size", 0),
                                "status": "completed",
                            }
                        )

        if snapshot_list:
            # Performance: Execute Postgres procedure to upsert snapshots in a single round-trip
            snapshots_json = json.dumps(snapshot_list)
            self.env.cr.execute(
                "SELECT upsert_backup_snapshots(%s, %s, %s, %s, %s)",
                (
                    self.id,
                    self.website_id.id or None,
                    self.company_id.id or None,
                    snapshots_json,
                    self.env.uid,
                )
            )
            # The procedure returns the list of newly inserted snapshot_ids
            new_snapshot_ids = [row[0] for row in self.env.cr.fetchall()]

            # Verification and anomaly reporting only for NEW snapshots to prevent alert spam
            if self.minimum_size_mb > 0 and new_snapshot_ids:
                new_snaps = [
                    s for s in snapshot_list if s["snapshot_id"] in new_snapshot_ids
                ]
                # Sort by start_time to check the absolute latest
                new_snaps.sort(key=lambda x: x["start_time"] or "", reverse=True)
                for c in new_snaps:
                    snap_mb = c.get("size_bytes", 0) / (1024 * 1024)
                    if snap_mb < self.minimum_size_mb:
                        err_msg = f"""Snapshot Anomaly: Snapshot {c.get('snapshot_id')} is {snap_mb:.2f} MB, below the {self.minimum_size_mb} MB minimum."""
                        self.report_backup_failure(err_msg)

    # Failed jobs in a row (newest first, any job type) after which a configuration is reported.
    CONSECUTIVE_FAILED_JOBS_ALERT = 3

    # [@ANCHOR: backup_management:backup_job_problems]
    # Verified by [@ANCHOR: backup_management:test_backup_job_problems]
    def _backup_job_problems(self, now):
        """The messages for what is wrong with this configuration's jobs, empty when nothing is.
        Two things are reported: its newest CONSECUTIVE_FAILED_JOBS_ALERT jobs all failed (the worker cannot run or report
        jobs; 2026-10-27 to 11-05 it was refused by Odoo with a rotated key, ticket 116), or it has had jobs for more than
        26 hours and none of them has succeeded in the last 26 hours. Jobs the pending-timeout marks failed count as failed.
        A configuration with no job older than 26 hours is not judged (a new one is not alarming). Documented in
        backup_management/README.md ("Backup health")."""
        self.ensure_one()
        problems = []
        Job = self.env["backup.job"]
        limit_time = now - datetime.timedelta(hours=26)
        # Only backup jobs count: hourly sync_snapshots jobs succeed while every real backup fails. Jobs without an
        # action predate the field and are counted.
        backups = [("config_id", "=", self.id), "|", ("action", "=", False), ("action", "in", ["kopia", "pgbackrest"])]
        newest = Job.search(backups, order="create_date desc, id desc", limit=self.CONSECUTIVE_FAILED_JOBS_ALERT)
        if len(newest) == self.CONSECUTIVE_FAILED_JOBS_ALERT and all(job.state == "failed" for job in newest):
            problems.append(
                f"Backup Jobs Failing: the last {len(newest)} jobs for {self.name} all failed (newest: job {newest[0].id}). "
                "Check the backup worker."
            )
        if Job.search_count(backups + [("create_date", "<", limit_time)], limit=1) and not Job.search_count(
            backups + [("state", "=", "done"), ("create_date", ">=", limit_time)], limit=1
        ):
            problems.append(
                f"No Successful Backup Job: no job for {self.name} has succeeded in over 26 hours. Check the backup worker."
            )
        return problems

    @api.private
    @api.model
    def cron_sync_all_backups(self):
        # [@ANCHOR: backup_management:COMM_cron_sync_all_backups]

        # Verified by [@ANCHOR: backup_management:COMM_test_backup_cron]
        # Use Service ID for security & audit trails
        svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
            "backup_management.user_backup_service_internal"
        )
        configs = self.env["backup.config"].with_user(svc_uid).search([], limit=1000)
        now = fields.Datetime.now()
        
        start_times = {}
        if configs:
            self.env.cr.execute("""
                SELECT config_id, MAX(start_time)
                FROM backup_snapshot
                WHERE config_id IN %s AND start_time <= %s AND status IS DISTINCT FROM 'partial'
                GROUP BY config_id
            """, (tuple(configs.ids), now))  # audit-ignore-sql: Tested by [@ANCHOR: backup_management:COMM_test_backup_cron]  # fmt: skip
            start_times = {row[0]: row[1] for row in self.env.cr.fetchall()}
            
        # A drill still queued or running is not queued again behind itself (last_drill_time only moves when one finishes).
        drill_active = set(
            self.env["backup.job"]
            .search([("config_id", "in", configs.ids), ("action", "=", "restore_drill"), ("state", "in", ["pending", "processing"])], limit=1000)
            .mapped("config_id")
            .ids
        )
        for conf in configs:
            # A stored path the validator no longer accepts (the allowed bases changed, or a symlink now leads
            # elsewhere) must not stop the sync, the stale-backup alerts and the drills of every other configuration.
            try:
                conf.action_sync_snapshots()
            except UserError as exc:
                conf.report_backup_failure(_("Backup sync refused: %s", exc))
                continue

            # A kopia snapshot with unreadable files (status "partial") is not a complete copy and does not count as fresh.
            # A snapshot dated in the future (clock skew) is ignored by the query above. A configuration with no usable
            # snapshot is judged by its own age instead, so one that never produced a snapshot still alerts.
            latest_start_time = start_times.get(conf.id) or conf.create_date
            problems = []
            if latest_start_time and (now - latest_start_time).total_seconds() > (
                26 * 60 * 60
            ):  # 26 hours (allows for 24h cron jitter without false positives)
                stale_msg = f"""Stale Backup Alert: No new snapshots detected for {conf.name} in over 26 hours."""
                problems.append(stale_msg)

            # Reported every hour for as long as it lasts: the incident is deduplicated by source, so it stays one open
            # incident, and pager.incident re-pages it while nobody acknowledges it (REPAGE_HOURS).
            problems.extend(conf._backup_job_problems(now))
            # One report per configuration per run: pager.incident drops a second report for the same source within 60 s.
            if problems:
                conf.report_backup_failure("\n".join(problems), health=True)
            else:
                conf._resolve_backup_health()

            if conf.restore_drill_script:
                delta_drill = (
                    (now - conf.last_drill_time).total_seconds()
                    if conf.last_drill_time
                    else 9999999
                )
                if delta_drill > (7 * 24 * 60 * 60) and conf.id not in drill_active:  # 7 Days
                    conf._execute_restore_drill()

    @api.private
    @api.model
    def cron_trigger_scheduled_backups(self):
        """Creates a real backup for every `backup.config`, on this cron's own daily schedule
        (matching the `keep_daily` retention field's own name/intent -- one full backup per day,
        retained `keep_daily` days; see `cron.xml`'s own record for the schedule itself).

        `action_trigger_backup()` -- the method that actually runs
        `pgbackrest backup`/`kopia snapshot create` -- would otherwise have no caller anywhere in
        this codebase except the "Run Backup Now" UI button and this module's own tests.
        `cron_sync_all_backups()` above only ever SYNCS/lists existing snapshots
        (`pgbackrest info`/`kopia snapshot list`), it never creates a new one. Without a scheduled
        caller, real backups would silently stop the moment manual triggering stopped, and
        production would have no fresh backups at all."""
        # [@ANCHOR: backup_management:COMM_cron_trigger_scheduled_backups]

        # Verified by [@ANCHOR: backup_management:COMM_test_cron_trigger_scheduled_backups]
        # Use Service ID for security & audit trails, matching cron_sync_all_backups() above.
        svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
            "backup_management.user_backup_service_internal"
        )
        configs = self.env["backup.config"].with_user(svc_uid).search([], limit=1000)
        # A backup still queued or running is not queued again behind itself (a worker that was down for days, or a long
        # run, would otherwise leave one extra backup per day to run back to back, or alongside "Run Backup Now").
        active = {
            (job.config_id.id, job.action)
            for job in self.env["backup.job"].search(
                [("config_id", "in", configs.ids), ("action", "in", ["kopia", "pgbackrest"]), ("state", "in", ["pending", "processing"])],
                limit=100000,
            )
        }
        for conf in configs:
            if (conf.id, conf.engine) in active:
                continue
            # A stored path the validator no longer accepts must not stop the backups of every configuration after it
            # (and roll back the jobs already queued in this run).
            try:
                conf.action_trigger_backup()
            except UserError as exc:
                conf.report_backup_failure(_("Scheduled backup refused: %s", exc))
