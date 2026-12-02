# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
import grp
import uuid
import json
import os
import psutil
import subprocess
import logging

import re
from odoo import models, fields, api, _
from odoo.exceptions import AccessError, UserError, ValidationError
from odoo.addons.distributed_redis_cache.redis_cache import (
    distributed_cache,
    notify_model_invalidation,
)
from odoo.addons.zero_sudo import public_rpc

# The daemon polls at the sender's own interval, so a healthy sender reads as late near the boundary (sender
# jitter, poll phase). A beat counts as current until one and a half intervals have passed.
HEARTBEAT_GRACE_FACTOR = 1.5


def heartbeat_is_current(last_heartbeat, now, interval_sec):
    # [@ANCHOR: pager_duty:heartbeat_is_current]
    # Verified by [@ANCHOR: test_heartbeat_is_current]
    """True when the last beat is no older than the interval plus its grace; `now` is passed in."""
    return (now - last_heartbeat).total_seconds() <= interval_sec * HEARTBEAT_GRACE_FACTOR


_logger = logging.getLogger(__name__)

FEED_NAME_RE = re.compile(r"^[a-z0-9][a-z0-9_.-]{0,63}\Z")  # the same shape the monitor daemon accepts


# [@ANCHOR: pager_duty_pager_check_pager_check]
class PagerCheck(models.Model):
    """
    Configurable monitoring check.
    This model is multi-tenant and multi-website, partitioned by website_id.
    """

    _name = "pager.check"
    _description = "Graphical Pager Duty Check"
    _order = "name asc"

    name = fields.Char(string="Check Name / Source", required=True)
    website_id = fields.Many2one("website", string="Website", ondelete="cascade")
    company_id = fields.Many2one("res.company", string="Company", required=True, default=lambda self: self.env.company)
    # "never_run" is a check no monitor has ever produced a result for. It used to start as "passing", so a daemon that
    # was never installed left every check looking healthy (found on hams1, 2026-10-12: 24 checks "passing", none ever run).
    status = fields.Selection(
        [
            ("never_run", "Never Run"),
            ("passing", "Passing"),
            ("failing", "Failing"),
            ("maintenance", "Maintenance"),
        ],
        string="Status",
        default="never_run",
        readonly=True,
    )
    last_run = fields.Datetime(string="Last Run", readonly=True)
    check_type = fields.Selection(
        [
            ("system", "System Resource (Disk/RAM/CPU/IO)"),
            ("dns", "DNS Resolution"),
            ("http", "HTTP(S) Endpoint"),
            ("http3", "HTTP/3 (QUIC) Endpoint"),
            ("tcp", "TCP Socket"),
            ("udp", "UDP Datagram"),
            ("redis", "Redis Server (Ping)"),
            ("rabbitmq", "RabbitMQ Server (AMQP)"),
            ("xmlrpc", "XML-RPC Method"),
            ("jsonrpc", "JSON-RPC Method"),
            ("postgres", "PostgreSQL DB (Ping)"),
            ("log", "Log File Tail"),
            ("ssl", "SSL/TLS Certificate Expiry"),
            ("anomaly", "Anomaly Detection (SQL Baseline)"),
            ("synthetic", "Synthetic Journey (Script)"),
            ("certbot", "Certbot Readiness / Dry-Run"),
            ("pg_dump", "PostgreSQL Backup (Dry-Run)"),
            ("nginx", "Nginx Config (Syntax Check)"),
            ("logrotate", "Logrotate (Dry-Run)"),
            ("cloudflared", "Cloudflare Tunnel (Pre-Flight)"),
            ("smtp_dryrun", "SMTP Login (Dry-Run)"),
            ("icmp", "ICMP Ping"),
            ("heartbeat", "Heartbeat (Push Monitor)"),
            ("docker", "Docker Container Health"),
            ("playwright", "Playwright Synthetic Journey"),
            ("bash", "Sandboxed Bash Script"),
            ("executable", "Sandboxed Arbitrary Executable"),
            ("smart", "SMART Disk Health"),
            ("file_absent", "File Must Not Exist (e.g. reboot-required)"),
            ("freshness", "Data Freshness (newest record / last good run too old)"),
            ("memcached", "Memcached Server (Ping)"),
            ("ssh", "SSH Handshake"),
            ("systemd", "Systemd Service Status"),
            ("ftp", "FTP Login"),
            ("imap", "IMAP Login"),
            ("pop3", "POP3 Login"),
            ("mysql", "MySQL/MariaDB DB (Ping)"),
            ("snmp", "SNMP Get"),
            ("ldap", "LDAP Server"),
            ("ntp", "NTP Server"),
            ("load", "System Load Average"),
        ],
        string="Monitor Type",
        required=True,
    )

    snmp_community = fields.Char(string="SNMP Community", default="public")
    snmp_oid = fields.Char(string="SNMP OID")
    partition = fields.Char(
        string="Disk Partition",
        default="/",
        help="Specific mount point to check for disk usage.",
    )
    ignored_services = fields.Text(
        string="Ignored Services",
        help="Comma-separated list of systemd services to ignore when monitoring all failures (e.g., 'fwupd-refresh.service').",
    )
    warning_threshold = fields.Integer(string="Warning Threshold %")

    target = fields.Char(
        string="Target (Host/URL/File)",
        help="Prefix with ENV: to inject environment variables.",
    )
    port = fields.Integer(string="Port")
    payload_send = fields.Char(string="Send Payload (String)")
    payload_send_hex = fields.Char(string="Send Payload (Hex)")
    payload_expect = fields.Char(string="Expect Output")

    dbname = fields.Char(string="DB Name")
    dbuser = fields.Char(string="Username (DB/SMTP)")
    dbpass = fields.Char(string="Password (DB/SMTP)", password=True)
    query = fields.Text(string="SQL Query (Returns Integer)")
    script = fields.Char(string="Shell Script Command")
    rpc_method = fields.Char(string="RPC Method", help="e.g. execute_kw")
    rpc_params = fields.Text(
        string="RPC Params (JSON Array/Dict)",
        help="e.g. ['db', 2, 'pass', 'res.partner', 'search', [[]]]",
    )

    regex = fields.Char(string="Regex Pattern")
    critical_threshold = fields.Integer(string="Critical Threshold %")
    interval = fields.Integer(string="Polling Interval (sec)", default=60)
    grace_period = fields.Integer(
        string="Startup Grace Period (sec)",
        default=0,
        help="Seconds to wait after daemon startup before reporting failures.",
    )
    max_age_seconds = fields.Integer(
        string="Maximum Age (sec)",
        default=0,
        help="Freshness checks: the check fails when the newest record, or the last successful run, is older than this. "
        "The target says where to look: redis-zset:<key> (newest score of a sorted set), redis-key:<key> (a stored epoch "
        "or ISO time), file:<path> (modification time), unit:<name>.service (end of the last successful run of a "
        "timer-driven oneshot unit) or feed:<name>[,<name>] (the stamp a daemon keeps in the Odoo parameter ham_feed.<name>: "
        "fails when its last good data is older than this).",
    )
    failure_threshold = fields.Integer(
        string="Failures Before Reporting",
        default=3,
        help="The monitor reports a failure only after the check has failed this many runs in a row. After a failed run it "
        "runs the check again within seconds instead of waiting a whole polling interval, so a transient failure is "
        "cleared quickly and a real one is reported after about a minute. 1 reports the first failure.",
    )
    active = fields.Boolean(default=True)

    parent_check_id = fields.Many2one(
        "pager.check",
        string="Parent Check (Dependency)",
        help="If parent fails, this check is suppressed.",
    )
    maintenance_start = fields.Datetime(string="Maintenance Start")
    maintenance_end = fields.Datetime(string="Maintenance End")

    code_payload = fields.Text(string="Script Code (Python/Bash)")
    executable_path = fields.Char(
        string="Executable Path/Name", help="e.g., ./my_binary"
    )
    executable_args = fields.Char(
        string="Executable Arguments", help="e.g., --check --verbose"
    )
    sandbox_downloads = fields.Text(
        string="Sandbox Downloads",
        help="Provide one entry per line in the format: URL, then SHA-256, then Filename. Downloaded into the sandbox before execution.",
    )
    sandbox_network_access = fields.Selection(
        [
            ("loopback", "Loop-back network only (more secure)"),
            ("full", "Full network access"),
        ],
        string="Network Access",
        default="loopback",
        help="Full network access allows reaching the internet and LAN (SSRF risk). Loop-back restricts the sandbox to local interfaces.",
    )

    auto_remediate_script = fields.Char(
        string="Auto-Remediation Script",
        help="Executed locally by daemon if check fails (e.g., /opt/reboot.sh)",
    )
    comment = fields.Text(
        string="Comments",
        help="Multi-line comments for documentation. This will appear natively in the JSON configuration.",
    )

    heartbeat_uuid = fields.Char(
        string="Heartbeat UUID", default=lambda self: str(uuid.uuid4()), readonly=True
    )
    last_heartbeat = fields.Datetime(string="Last Heartbeat", readonly=True)

    _name_uniq = models.Constraint("UNIQUE(name, website_id)", "The check name must be unique per website!")
    _uuid_uniq = models.Constraint("UNIQUE(heartbeat_uuid)", "The heartbeat UUID must be unique!")
    _name_not_empty = models.Constraint("CHECK(LENGTH(TRIM(name)) > 0)", "The check name cannot be empty or just spaces.")
    _interval_positive = models.Constraint("CHECK(interval > 0)", "The polling interval must be strictly greater than zero.")
    _grace_period_non_negative = models.Constraint("CHECK(grace_period >= 0)", "The grace period cannot be negative.")
    _max_age_non_negative = models.Constraint("CHECK(max_age_seconds >= 0)", "The maximum age cannot be negative.")
    _failure_threshold_positive = models.Constraint(
        "CHECK(failure_threshold >= 1)", "A check must be allowed to fail at least once before it is reported."
    )

    @api.model
    @distributed_cache()
    # [@ANCHOR: pager_duty:get_check_id_by_uuid]
    def _get_check_id_by_uuid(self, hb_uuid, override_svc_uid=None):
        if not hb_uuid:
            return False
        svc_uid = override_svc_uid or self.env[
            "zero_sudo.security.utils"
        ]._get_service_uid("pager_duty.user_pager_service_internal")
        check = (
            self.env["pager.check"]
            .with_user(svc_uid)
            .search([("heartbeat_uuid", "=", hb_uuid)], limit=1)
        )
        return check.id if check else False

    # The pager.check fields action_push_to_json() writes into the daemon's config file (plus `active`, which decides whether a
    # check is exported at all). The daemon's own runtime writes (status, last_run, last_heartbeat) are not here: a heartbeat write
    # must not rewrite the file.
    _CONFIG_EXPORT_FIELDS = frozenset(
        {
            "name", "website_id", "check_type", "target", "port", "payload_send", "payload_send_hex", "payload_expect",
            "dbname", "dbuser", "dbpass", "query", "script", "rpc_method", "rpc_params", "regex", "critical_threshold",
            "warning_threshold", "snmp_community", "snmp_oid", "partition", "ignored_services", "interval",
            "grace_period", "max_age_seconds", "failure_threshold", "active", "parent_check_id", "maintenance_start", "maintenance_end",
            "code_payload", "executable_path", "executable_args", "sandbox_downloads", "sandbox_network_access",
            "auto_remediate_script", "comment", "heartbeat_uuid",
        }
    )

    # [@ANCHOR: pager_duty:schedule_config_export]
    def _schedule_config_export(self):
        """Rewrite the daemon's pager_config.json once, after the transaction that changed the checks commits.

        Until now the file was only written by the "Push to Daemon" button, so a check deleted any other way (a migration, a module
        upgrade, unlink from a shell) stayed in the file and the monitor kept polling it, and paging for it, indefinitely (the
        retired QRZ Scraper check, incident 39). Deferred to post-commit so a rolled-back change never reaches the file, and
        coalesced so a bulk change writes it once. A failed export is logged, never raised: the change itself has committed."""
        callbacks = self.env.cr.postcommit
        if callbacks.data.get("pager_check_config_export"):
            return
        callbacks.data["pager_check_config_export"] = True
        registry = self.env.registry
        svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid("pager_duty.user_pager_service_internal")

        def export_config():
            try:
                with registry.cursor() as cr:
                    env = api.Environment(cr, svc_uid, {})
                    result = env["pager.check"].action_push_to_json()
                    if result["params"]["type"] == "danger":
                        _logger.warning("Automatic pager config export failed: %s", result["params"]["message"])
            except (OSError, UserError, AccessError):
                _logger.exception("Automatic pager config export failed; the daemon keeps its previous configuration")

        callbacks.add(export_config)

    @api.model_create_multi
    # [@ANCHOR: pager_duty:pager_check_create]
    def create(self, vals_list):
        records = super(PagerCheck, self).create(vals_list)
        notify_model_invalidation(self.env, self._name)
        self._schedule_config_export()
        return records

    # [@ANCHOR: pager_duty:pager_check_write]
    def write(self, vals):
        res = super(PagerCheck, self).write(vals)
        notify_model_invalidation(self.env, self._name)
        if self._CONFIG_EXPORT_FIELDS.intersection(vals):
            self._schedule_config_export()
        return res

    # [@ANCHOR: pager_duty:pager_check_unlink]
    def unlink(self):
        notify_model_invalidation(self.env, self._name)
        res = super(PagerCheck, self).unlink()
        self._schedule_config_export()
        return res

    @api.model
    # [@ANCHOR: pager_duty:pager_check_valid_field_parameter]
    def _valid_field_parameter(self, field, name):
        return name == "password" or super()._valid_field_parameter(field, name)

    @public_rpc
    @api.model
    def feed_stamp(self, name):
        """The stamp a hams.com daemon keeps for one feed, i.e. the value of the system parameter `ham_feed.<name>` (False
        when it is not set). The pager monitor reads feed freshness through this and nothing wider: it cannot name any other
        parameter. Callers: Pager Duty admins and service accounts, as for rpc_ensure_executable."""
        # [@ANCHOR: pager_duty:pager_check_feed_stamp]
        # Verified by [@ANCHOR: pager_duty:test_feed_stamp_reads_only_ham_feed_parameters]
        user = self.env.user
        if not (
            user.has_group("base.group_system")
            or user.has_group("pager_duty.group_pager_admin")
            or user.has_group("pager_duty.group_pager_service")
        ):
            raise AccessError(_("Only Pager Duty admins or service accounts can read a feed stamp."))
        if not isinstance(name, str) or not FEED_NAME_RE.match(name):
            raise ValidationError(_("%s is not a feed name (a-z, 0-9, '_', '.', '-').", name))
        return self.env["zero_sudo.security.utils"]._read_system_param("ham_feed." + name) or False

    # [@ANCHOR: pager_duty:pager_check_report_status]
    # Verified by [@ANCHOR: pager_duty:test_report_status_sets_only_status_and_last_run]
    @public_rpc
    def report_status(self, passing):
        """The monitor's report of a check's latest run: sets `status` (passing or failing) and `last_run` (now) and nothing
        else, so the monitor's key needs no generic `write` on a check (target, command, password, remediation script)."""
        user = self.env.user
        if not (
            user.has_group("base.group_system")
            or user.has_group("pager_duty.group_pager_admin")
            or user.has_group("pager_duty.group_pager_service")
        ):
            raise AccessError(_("Only Pager Duty admins or service accounts can report a check's status."))
        return self.write({"status": "passing" if passing else "failing", "last_run": fields.Datetime.now()})

    @public_rpc
    @api.model
    def rpc_ensure_executable(self, cmd_name):
        """
        Ensures that a binary is available for the monitoring daemon.
        Restricted to a known allow-list of safe monitoring tools.
        """
        # [@ANCHOR: rpc_ensure_executable_security]
        # Consumer-first review, 2026-09-13: this is a plain @api.model method, not gated by
        # ir.model.access on `pager.check` itself -- Odoo's own RPC dispatch (web/dataset/call_kw)
        # never checks model access before invoking a method call; access is only enforced lazily
        # when the method body itself touches a field via search()/read()/write(), none of which
        # this method does on `pager.check`. The allow-list below stops an arbitrary command from
        # being provisioned, but nothing stopped an arbitrary AUTHENTICATED user (any signed-up
        # portal ham, not just a pager admin) from triggering the elevated
        # binary_downloader.user_binary_downloader_service account to provision one of the
        # allow-listed binaries at will -- the existing test (test_02_rpc_ensure_executable_
        # security) only ever exercised the allow-list, never caller authorization, as the default
        # (effectively admin) test user. Gated to the same groups `ir.model.access.csv` already
        # grants real access to `pager.check` itself (group_pager_admin, group_pager_service),
        # matching this model's own established access scope rather than inventing a new one.
        #
        # The gate above must not also accept a bare
        # `user.is_service_account`, which does NOT match the scope the comment claims. That
        # flag is set on EVERY service account in the whole database (caching, cloudflare,
        # backup_management, compliance, daemon_key_manager, binary_downloader,
        # user_websites, ...), so it admitted dozens of accounts that ir.model.access.csv
        # grants no access to `pager.check` at all -- including this module's OWN
        # `user_pager_incident_creator`, whose group membership was deliberately narrowed
        # away from group_pager_service (see security.xml's own comment on
        # group_pager_incident_creator) precisely so that the account handling
        # externally-triggered, lower-trust input -- any daemon's report, any inbound email
        # to info@/postmaster@, ham_relay_bridge's theft-case intake -- could no longer
        # touch pager.check. The disjunct silently gave that narrowing back for this one
        # elevated RPC. It is also redundant for the real caller: the only caller in the
        # tree is generalized_monitor.py's verify_and_install_dependencies(), which
        # authenticates as `pager_service_internal` (pager-os-monitor.service pins
        # ODOO_USER, and generalized_monitor.get_odoo_client defaults to the same login),
        # and that account already holds group_pager_service.
        user = self.env.user
        if not (
            user.has_group("base.group_system")
            or user.has_group("pager_duty.group_pager_admin")
            or user.has_group("pager_duty.group_pager_service")
        ):
            raise AccessError(_("Only Pager Duty admins or service accounts can provision monitoring executables."))

        allow_list = {
            "dig",
            "snmpget",
            "pg_dump",
            "nginx",
            "certbot",
            "logrotate",
            "curl",
            "ping",
            "docker",
            "systemctl",
            "cloudflared",
        }
        if cmd_name not in allow_list:
            _logger.warning("Unauthorized binary provisioning request: %s", cmd_name)
            return {"status": "error", "message": _("Command not in allow-list.")}

        if not cmd_name or not isinstance(cmd_name, str) or "/" in cmd_name:
            return {"status": "error", "message": _("Invalid command name.")}
        try:
            # binary_downloader depends on pager_duty, so pager_duty can't
            # hard-depend back on it (see this module's 'depends_cycle'
            # manifest entry) -- must confirm it's actually installed
            # BEFORE resolving its service account. Resolving the account
            # first (the old order) hit an uncaught Postgres exception
            # from zero_sudo_get_service_uid() when binary_downloader
            # wasn't installed, since that's not a Python ValueError/
            # UserError/AccessError any of this method's except clauses
            # catch -- it also aborts the current DB transaction.
            if not self.env["zero_sudo.security.utils"]._resolve_dependency_cycle(
                "binary_downloader"
            ):
                return {
                    "status": "error",
                    "message": _("binary_downloader module not installed."),
                }

            # We must use with_user for service accounts to ensure minimum privilege.
            svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
                "binary_downloader.user_binary_downloader_service"
            )
            path = self.env["binary.manifest"].with_user(svc_uid).ensure_executable(cmd_name)
            return {"status": "ok", "path": path}
        except (ValueError, FileNotFoundError, PermissionError, UserError) as e:
            # UserError is what binary_manifest.ensure_executable() actually
            # raises when an allow-listed command has no manifest entry
            # configured yet -- that's a routine "not set up" case for this
            # RPC endpoint, not an unexpected error, and must be reported
            # the same graceful way as the other failure branches here.
            _logger.warning("Executable provisioning failed for %s: %s", cmd_name, e)
            return {"status": "error", "message": str(e)}
        except (KeyError, ValueError) as e:  # audit-ignore-catch-all
            _logger.error(
                "Unexpected error during executable provisioning for %s: %s",
                cmd_name,
                e,
            )
            return {"status": "error", "message": _("Internal server error.")}

    @public_rpc
    @api.model
    # [@ANCHOR: pager_duty:check_heartbeat_rpc]
    def check_heartbeat_rpc(self, hb_uuid, interval_sec):
        check_id = self._get_check_id_by_uuid(hb_uuid)
        if not check_id:
            return False
        check = self.env["pager.check"].browse(check_id)
        if not check.last_heartbeat:
            return False
        return heartbeat_is_current(check.last_heartbeat, fields.Datetime.now(), interval_sec)

    # [@ANCHOR: pager_duty:monitor_group_id]
    # Verified by [@ANCHOR: pager_duty:test_monitor_group_id]
    @staticmethod
    def _monitor_group_id():
        """The gid of the monitor's OS group, or None on a host where that account does not exist."""
        for entry in grp.getgrall():
            if entry.gr_name == "hamsd_pager_monitor":
                return entry.gr_gid
        return None

    @api.model
    def _get_config_path(self):
        # Prefer the system-wide writable configuration directory in production/test environments
        # ADR-0070 restricts daemon directories to read-only for Odoo workers.
        # [@ANCHOR: generalized_pager_config_path]
        _ = self.env["zero_sudo.security.utils"]._get_service_uid(
            "pager_duty.user_pager_service_internal"
        )
        sys_config_dir = self.env["zero_sudo.security.utils"]._get_system_param("pager_duty.config_dir", default="/opt/hams/etc")
        if os.path.exists(sys_config_dir) and os.access(sys_config_dir, os.W_OK):
            return os.path.join(sys_config_dir, "pager_config.json")

        base_dir = os.path.abspath(
            os.path.join(os.path.dirname(__file__), "..", "daemon")
        )
        return os.path.join(base_dir, "pager_config.json")

    # [@ANCHOR: pager_duty:pager_check_unlink_all]
    def _unlink_all(self, model_name):
        """Delete every record of a model, 1000 at a time (never loading them all)."""
        model = self.env[model_name]
        while True:
            batch = model.search([], limit=1000)
            if not batch:
                return
            batch.unlink()

    # [@ANCHOR: pager_duty:action_pull_from_json]
    @public_rpc
    def action_pull_from_json(self):
        path = self._get_config_path()
        if not os.path.exists(path):
            raise UserError(_("No JSON configuration found at %s") % path)
        try:
            with open(path, "r", encoding="utf-8") as f:
                data = json.load(f)
        except json.JSONDecodeError as e:
            _logger.error("JSON parse error at %s: %s", path, e)
            raise UserError(_("Invalid JSON Format in %s: %s") % (path, str(e)))
        except IOError as e:
            _logger.error("IO error reading %s: %s", path, e)
            raise UserError(_("Failed to read configuration file: %s") % str(e))

        self._unlink_all("pager.check")

        # Parse Log Analyzer Config
        if isinstance(data, dict) and "log_analyzer" in data:
            log_config = data["log_analyzer"]
            self._unlink_all("pager.log.file")
            self._unlink_all("pager.log.pattern")

            for fp in log_config.get("files", []):
                self.env["pager.log.file"].create({"filepath": fp})
            for pat in log_config.get("patterns", []):
                self.env["pager.log.pattern"].create(
                    {
                        "name": pat.get("name", "Unnamed"),
                        "regex": pat.get("regex", ""),
                        "severity": pat.get("severity", "high"),
                    }
                )

        checks = data.get("checks", []) if isinstance(data, dict) else []
        for check in checks:
            self.env["pager.check"].create(
                {
                    "name": check.get("name", "Unnamed"),
                    "website_id": check.get("website_id"),
                    "check_type": check.get("type", "system"),
                    "target": check.get("target", ""),
                    "port": check.get("port", 0),
                    "payload_send": check.get("send", ""),
                    "payload_send_hex": check.get("send_hex", ""),
                    "payload_expect": check.get("expect", ""),
                    "dbname": check.get("dbname", ""),
                    "dbuser": check.get("user", ""),
                    "dbpass": check.get("password", ""),
                    "query": check.get("query", ""),
                    "script": check.get("script", ""),
                    "rpc_method": check.get("rpc_method", ""),
                    "rpc_params": check.get("rpc_params", ""),
                    "regex": check.get("regex", ""),
                    "critical_threshold": check.get("critical", 0),
                    "warning_threshold": check.get("warning", 0),
                    "snmp_community": check.get("snmp_community", ""),
                    "snmp_oid": check.get("snmp_oid", ""),
                    "partition": check.get("partition", "/"),
                    "ignored_services": check.get("ignored_services", ""),
                    "interval": check.get("interval", 60),
                    "grace_period": check.get("grace", 0),
                    "max_age_seconds": check.get("max_age", 0),
                    "failure_threshold": check.get("threshold", 1),
                    "auto_remediate_script": check.get("remediate", ""),
                    "comment": check.get("comment", ""),
                    "code_payload": check.get("code_payload", ""),
                    "executable_path": check.get("executable_path", ""),
                    "executable_args": check.get("executable_args", ""),
                    "sandbox_downloads": check.get("sandbox_downloads", ""),
                    "sandbox_network_access": check.get(
                        "sandbox_network_access", "loopback"
                    ),
                    "maintenance_start": check.get("maint_start"),
                    "maintenance_end": check.get("maint_end"),
                }
            )

        all_checks = self.env["pager.check"].search([], limit=1000)
        name_to_id = {rec.name: rec.id for rec in all_checks}
        for check in checks:
            if (
                check.get("parent")
                and check.get("parent") in name_to_id
                and check.get("name") in name_to_id
            ):
                check_rec = self.env["pager.check"].browse(name_to_id[check.get("name")])
                if check_rec:
                    check_rec.write({"parent_check_id": name_to_id[check.get("parent")]})

        return {
            "type": "ir.actions.client",
            "tag": "display_notification",
            "params": {
                "title": _("Import Successful"),
                "message": _("Database checks updated from JSON file."),
                "type": "success",
                "sticky": False,
            },
        }

    @public_rpc
    def action_push_to_json(self):
        # [@ANCHOR: generalized_pager_config]
        checks = self.env["pager.check"].search([("active", "=", True)], limit=1000)
        check_list = []
        for check in checks:
            check_dict = {
                "id": check.id,
                "name": check.name,
                "type": check.check_type,
                "target": check.target,
                "interval": check.interval,
            }
            if check.port:
                check_dict["port"] = check.port
            if check.payload_send:
                check_dict["send"] = check.payload_send
            if check.payload_send_hex:
                check_dict["send_hex"] = check.payload_send_hex
            if check.payload_expect:
                check_dict["expect"] = check.payload_expect
            if check.dbname:
                check_dict["dbname"] = check.dbname
            if check.dbuser:
                check_dict["user"] = check.dbuser
            if check.dbpass:
                check_dict["password"] = check.dbpass
            if check.query:
                check_dict["query"] = check.query
            if check.script:
                check_dict["script"] = check.script
            if check.rpc_method:
                check_dict["rpc_method"] = check.rpc_method
            if check.rpc_params:
                check_dict["rpc_params"] = check.rpc_params
            if check.regex:
                check_dict["regex"] = check.regex
            if check.critical_threshold:
                check_dict["critical"] = check.critical_threshold
            if check.warning_threshold:
                check_dict["warning"] = check.warning_threshold
            if check.snmp_community:
                check_dict["snmp_community"] = check.snmp_community
            if check.snmp_oid:
                check_dict["snmp_oid"] = check.snmp_oid
            if check.partition and check.partition != "/":
                check_dict["partition"] = check.partition
            if check.ignored_services:
                check_dict["ignored_services"] = check.ignored_services
            if check.grace_period:
                check_dict["grace"] = check.grace_period
            if check.max_age_seconds:
                check_dict["max_age"] = check.max_age_seconds
            if check.failure_threshold > 1:
                check_dict["threshold"] = check.failure_threshold
            if check.parent_check_id:
                # The daemon matches the parent by id (a name is only unique per website). The name stays for
                # a daemon or a config file from before parent_id existed.
                check_dict["parent_id"] = check.parent_check_id.id
                check_dict["parent"] = check.parent_check_id.name
            if check.maintenance_start:
                check_dict["maint_start"] = check.maintenance_start.strftime("%Y-%m-%d %H:%M:%S")
            if check.maintenance_end:
                check_dict["maint_end"] = check.maintenance_end.strftime("%Y-%m-%d %H:%M:%S")
            if check.auto_remediate_script:
                check_dict["remediate"] = check.auto_remediate_script
            if check.comment:
                check_dict["comment"] = check.comment
            if check.check_type == "heartbeat":
                check_dict["uuid"] = check.heartbeat_uuid
            if check.website_id:
                check_dict["website_id"] = check.website_id.id
            if check.code_payload:
                check_dict["code_payload"] = check.code_payload
            if check.executable_path:
                check_dict["executable_path"] = check.executable_path
            if check.executable_args:
                check_dict["executable_args"] = check.executable_args
            if check.sandbox_downloads:
                check_dict["sandbox_downloads"] = check.sandbox_downloads
            if check.sandbox_network_access:
                check_dict["sandbox_network_access"] = check.sandbox_network_access
            check_list.append(check_dict)

        json_dict = {"checks": check_list}

        log_files = (
            self.env["pager.log.file"]
            .search([("active", "=", True)], limit=1000)
            .mapped("filepath")
        )
        log_patterns = self.env["pager.log.pattern"].search(
            [("active", "=", True)], limit=1000
        )

        json_dict["log_analyzer"] = {
            "files": log_files,
            "patterns": [
                {
                    "name": p.name,
                    "regex": p.regex,
                    "severity": p.severity,
                    "website_id": p.website_id.id if p.website_id else False,
                }
                for p in log_patterns
            ],
        }
        json_dict["odoo_database"] = self.env.cr.dbname

        json_content = json.dumps(json_dict, indent=2)
        path = self._get_config_path()
        write_error = None
        try:
            os.makedirs(os.path.dirname(path), exist_ok=True)
            # Credential file permissions: this file embeds plaintext dbpass/SMTP credentials for
            # every configured check (see the dbpass field above and its
            # `check_dict["password"]` write in this same method). A plain
            # open(path, "w") creates the file at the umask-default mode
            # (typically 0o644 -- world-readable), leaving a real window
            # (and, on umasks that don't restrict group/other, a permanent
            # state) where any other local account on the host can read
            # every monitored system's credentials. Using os.open() with
            # an explicit 0o600 mode at creation time -- not a chmod()
            # after the fact -- avoids the create-then-chmod race
            # entirely: the file is never briefly (or permanently)
            # world-readable.
            # Written beside the target and renamed over it: a failure part way (a full disk) leaves the previous file whole.
            # Truncating the target first left an empty one, which halts the daemon's next start ("Failed to parse ... as valid JSON").
            tmp_path = f"{path}.tmp.{os.getpid()}"
            fd = os.open(tmp_path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
            # The 0o600 mode argument above only applies when
            # os.open() actually CREATES the file. Re-exporting over a pager_config.json
            # that already exists -- the overwhelmingly common case, since every
            # action_push_to_json() after the first one does exactly that, and any file
            # left behind by a pre-fix export is 0o644 -- leaves the old, permissive mode
            # untouched, so the "never permanently world-readable" guarantee the comment
            # above claims did not actually hold for the file this method writes in
            # practice. fchmod() on the already-open, already-truncated fd tightens it
            # BEFORE any credential is written into it, so there is still no window where
            # the current contents are readable by another local account.
            try:
                with os.fdopen(fd, "w", encoding="utf-8") as f:
                    # The monitor runs as its own account, hamsd_pager_monitor (hams_shared MANIFEST): where that account exists the
                    # file is 0640 with its group, which odoo belongs to (chgrp to one's own group is allowed); elsewhere it stays 0600.
                    monitor_gid = self._monitor_group_id()
                    os.fchmod(f.fileno(), 0o600 if monitor_gid is None else 0o640)
                    if monitor_gid is not None:
                        os.fchown(f.fileno(), -1, monitor_gid)
                    # fd is now owned by `f` -- its own `with` exit closes it,
                    # on every path including a write failure, so there is no
                    # separate os.close() to pair with this os.open().
                    f.write(json_content)
                os.replace(tmp_path, path)
            finally:
                if os.path.exists(tmp_path):
                    os.unlink(tmp_path)
        except OSError as e:
            _logger.warning("Failed to write daemon configuration to %s: %s", path, e)
            write_error = e

        if write_error is not None:
            # The daemon config on disk is now stale and the daemon keeps monitoring with
            # the old checks, so the admin must not be told the export worked
            # (todo 4bc4eb36).
            return {
                "type": "ir.actions.client",
                "tag": "display_notification",
                "params": {
                    "title": _("Export Failed"),
                    "message": _(
                        "The daemon configuration could not be written to %(path)s: %(error)s. "
                        "The monitoring daemon is still using its previous configuration.",
                        path=path,
                        error=write_error.strerror or str(write_error),
                    ),
                    "type": "danger",
                    "sticky": True,
                },
            }

        return {
            "type": "ir.actions.client",
            "tag": "display_notification",
            "params": {
                "title": _("Export Successful"),
                "message": _("Checks exported to JSON daemon configuration."),
                "type": "success",
                "sticky": False,
            },
        }

    @api.model
    # [@ANCHOR: pager_duty:run_autodiscovery]
    def _run_autodiscovery(self):
        """Scans the host OS and systemd to build an optimal monitoring baseline."""
        checks = []

        # 1. Base System Resources & DNS
        checks.extend(
            [
                {
                    "name": "System Memory",
                    "check_type": "system",
                    "target": "memory",
                    "critical_threshold": 90,
                    "interval": 60,
                    "comment": "Autodiscovered RAM monitor",
                },
                {
                    "name": "System CPU",
                    "check_type": "system",
                    "target": "cpu",
                    "critical_threshold": 90,
                    "interval": 60,
                    "comment": "Autodiscovered CPU monitor",
                },
                {
                    "name": "System Load",
                    "check_type": "load",
                    "critical_threshold": 10,
                    "interval": 60,
                    "comment": "Autodiscovered system load monitor",
                },
                {
                    "name": "Systemd Failed Services Tracker",
                    "check_type": "systemd",
                    "target": "*",
                    "ignored_services": "fwupd-refresh.service, NetworkManager-wait-online.service",
                    "interval": 300,
                    "comment": "Autodiscovered global systemd failure tracker",
                },
                {
                    "name": "Provisioned Units In Operation",
                    "check_type": "synthetic",
                    "script": "python3 /opt/hams/src/hams_open/pager_duty/daemon/check_provisioned_units.py",
                    "interval": 300,
                    "comment": "Warns when a unit the hams_shared MANIFEST installs is missing, or its timer or service is not running",
                },
                {
                    "name": "IPv4 Root DNS Reachability",
                    "check_type": "synthetic",
                    "script": "dig -4 +time=3 +tries=1 @198.41.0.4 . NS",
                    "interval": 300,
                    "comment": "Verifies IPv4 network routing to root DNS servers",
                },
                {
                    "name": "IPv6 Root DNS Reachability",
                    "check_type": "synthetic",
                    "script": "dig -6 +time=3 +tries=1 @2001:503:ba3e::2:30 . NS",
                    "interval": 300,
                    "comment": "Verifies IPv6 network routing to root DNS servers",
                },
            ]
        )

        # 2. Physical Disks
        try:
            for partition in psutil.disk_partitions(all=False):
                if partition.fstype in ("ext4", "xfs", "btrfs", "zfs", "vfat"):
                    checks.append(
                        {
                            "name": f"Disk Space ({partition.mountpoint})",
                            "check_type": "system",
                            "target": "disk",
                            "partition": partition.mountpoint,
                            "critical_threshold": 90,
                            "interval": 300,
                            "comment": f"Autodiscovered disk space monitor for {partition.mountpoint}",
                        }
                    )
        except (KeyError, ValueError) as e:  # audit-ignore-catch-all
            _logger.warning("An error occurred getting disk partitions: %s", e)

        # 3. Common Services
        try:
            res = subprocess.run(
                [
                    "systemctl",
                    "list-units",
                    "--type=service",
                    "--state=active",
                    "--no-legend",
                    "--plain",
                ],
                capture_output=True,
                text=True,
                shell=False,
                timeout=15,
            )
            active_services = res.stdout

            if "postgresql.service" in active_services:
                checks.append(
                    {
                        "name": "PostgreSQL DB (Ping)",
                        "check_type": "postgres",
                        "target": "postgres",
                        "port": 5432,
                        "dbname": "postgres",
                        "dbuser": "postgres",
                        "interval": 60,
                        "comment": "Autodiscovered PostgreSQL instance",
                    }
                )
            if (
                "redis-server.service" in active_services
                or "redis.service" in active_services
            ):
                checks.append(
                    {
                        "name": "Redis Ping",
                        "check_type": "redis",
                        "target": "redis",
                        "port": 6379,
                        "interval": 60,
                        "comment": "Autodiscovered Redis instance",
                    }
                )
            if "rabbitmq-server.service" in active_services:
                checks.append(
                    {
                        "name": "RabbitMQ AMQP",
                        "check_type": "rabbitmq",
                        "target": "rabbitmq",
                        "port": 5672,
                        "interval": 60,
                        "comment": "Autodiscovered RabbitMQ instance",
                    }
                )
            if "nginx.service" in active_services:
                checks.append(
                    {
                        "name": "Nginx Config Readiness",
                        "check_type": "nginx",
                        "interval": 3600,
                        "comment": "Autodiscovered Nginx syntax check",
                    }
                )
            if "docker.service" in active_services:
                checks.append(
                    {
                        "name": "Docker Daemon",
                        "check_type": "systemd",
                        "target": "docker.service",
                        "interval": 60,
                        "comment": "Autodiscovered Docker daemon monitor",
                    }
                )
        except (KeyError, ValueError, subprocess.TimeoutExpired) as e:  # audit-ignore-catch-all
            _logger.warning("An error occurred interacting with systemd: %s", e)

        # 4. Odoo Web Server
        checks.append(
            {
                "name": "WSGI HTTP Ping",
                "check_type": "http",
                "target": "http://odoo:8069/api/v1/pager/ping",
                "payload_expect": '{"status": "ok"}',
                "interval": 60,
                "grace_period": 120,
                "comment": "Autodiscovered local Odoo WSGI loopback ping",
            }
        )

        # A no-change UPDATE of one shared row makes simultaneous autodiscoveries take turns: the later one fails
        # to serialize (REPEATABLE READ cannot see the earlier one's checks) and Odoo runs the request again.
        # UNIQUE(name, website_id) cannot do it: autodiscovered checks have no website, and NULL is never equal.
        self.env.cr.execute(
            "UPDATE res_company SET id = id WHERE id = %s", [self.env.ref("base.main_company").id]
        )
        existing_names = set(
            self.env["pager.check"].search([], limit=5000).mapped("name")
        )
        new_checks = []
        for check in checks:
            if check["name"] not in existing_names:
                new_checks.append(check)
                existing_names.add(check["name"])

        if new_checks:
            self.env["pager.check"].create(new_checks)

        # Always synchronize the JSON file after an autodiscovery run
        self.action_push_to_json()

    # [@ANCHOR: pager_duty:action_autodiscover]
    @public_rpc
    def action_autodiscover(self):
        self._run_autodiscovery()
        return {
            "type": "ir.actions.client",
            "tag": "display_notification",
            "params": {
                "title": _("Autodiscovery Complete"),
                "message": _(
                    "Scanned the system and injected optimal monitoring checks. Daemon configuration updated."
                ),
                "type": "success",
                "sticky": False,
            },
        }

    # [@ANCHOR: pager_duty:action_trigger_check]
    @public_rpc
    def action_trigger_check(self):
        return {
            "type": "ir.actions.client",
            "tag": "display_notification",
            "params": {
                "title": _("Daemon Notified"),
                "message": _(
                    "The external SRE daemon operates asynchronously outside of Odoo. It will execute this check on its next polling cycle."
                ),
                "type": "info",
                "sticky": False,
            },
        }

    @api.private
    @api.model
    # [@ANCHOR: pager_duty:update_lets_encrypt_domains]
    def update_lets_encrypt_domains(self, domains):
        """
        Updates the target of the 'certbot' pager checks to monitor the provided domains.
        """
        # A no-change UPDATE of one shared row makes simultaneous updates take turns: the later one fails to
        # serialize (REPEATABLE READ cannot see the earlier one's new check) and Odoo runs the request again.
        # UNIQUE(name, website_id) cannot do it: this check has no website, and NULL is never equal.
        self.env.cr.execute(
            "UPDATE res_company SET id = id WHERE id = %s", [self.env.ref("base.main_company").id]
        )
        certbot_checks = self.env["pager.check"].search(
            [("check_type", "=", "certbot")], limit=1
        )
        if not certbot_checks:
            # If there isn't one, we could optionally create one, or just ignore
            certbot_checks = self.env["pager.check"].create(
                {
                    "name": "Let's Encrypt Certbot Readiness",
                    "check_type": "certbot",
                    "interval": 86400,
                    "target": ",".join(domains),
                    "comment": "Auto-created by Let's Encrypt domain updater",
                }
            )
        else:
            certbot_checks.write({"target": ",".join(domains)})

        # This method used to also soft-depend on ham_dns to auto-create a matching A record when
        # ham_dns happened to be installed. Removed rather than fixed: the calling account
        # (user_pager_service_internal) had no ACL grant on ham.dns.record, the except clause
        # didn't even catch the resulting AccessError, and the create() itself was missing two
        # other required fields (zone_id, content) that this method never had a real way to
        # supply -- content's own comment admitted "Typically the IP would be determined from
        # the environment", never implemented. Auto-configuring a real DNS record needs a real
        # zone to put it in and a real public address to give it; neither exists in this
        # method's own scope today, so this stays pager_duty's own job (update the certbot
        # check's target) with no ham_dns side effect at all.
        self.action_push_to_json()

    @api.constrains("parent_check_id")
    # [@ANCHOR: pager_duty:check_parent_check_id]
    def _check_parent_check_id(self):
        if self._has_cycle("parent_check_id"):
            raise ValidationError(_("You cannot create recursive parent checks."))
