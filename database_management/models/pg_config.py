# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
import json
import os
import re
import secrets
import ipaddress
from odoo import models, fields, _
from odoo.addons.zero_sudo import public_rpc
from odoo.exceptions import UserError
import psycopg2
from psycopg2 import sql
import odoo.tools.sql


# [@ANCHOR: database_management_pg_config_database_pg_setting]
class DatabasePgSetting(models.Model):
    # [@ANCHOR: COMM_db_settings_audit]

    # # Verified by [@ANCHOR: COMM_test_pg_config_views]
    # This model is logically global as it tracks the overall PostgreSQL configuration
    # settings for the database cluster.
    _name = "database.pg.setting"
    _description = "PostgreSQL Configuration Parameter"
    _auto = False
    _order = "category asc, name asc"

    name = fields.Char(string="Parameter", readonly=True)
    setting = fields.Char(string="Current Value", readonly=True)
    unit = fields.Char(string="Unit", readonly=True)
    category = fields.Char(string="Category", readonly=True)
    short_desc = fields.Char(string="Description", readonly=True)
    context = fields.Char(string="Context", readonly=True)
    pending_restart = fields.Boolean(string="Pending Restart", readonly=True)

    # [@ANCHOR: COMM_db_pg_setting_init]
    def init(self):
        odoo.tools.sql.drop_view_if_exists(self.env.cr, self._table)
        self.env.cr.execute(
            """
            CREATE OR REPLACE VIEW database_pg_setting AS (
                SELECT
                    row_number() OVER (ORDER BY name) as id,
                    name,
                    setting,
                    unit,
                    category,
                    short_desc,
                    context,
                    pending_restart
                FROM pg_settings
            )
        """
        )


# [@ANCHOR: database_management_pg_config_pg_optimize_wizard]
class PgOptimizeWizard(models.TransientModel):
    _name = "pg.optimize.wizard"
    _description = "PostgreSQL Optimization Wizard"
    name = fields.Char(string="Name", default=lambda self: self._description)

    # [@ANCHOR: COMM_pg_optimize_wizard_server_is_local]
    def _server_is_local(self):
        self.env.cr.execute("SELECT inet_server_addr()::text")
        address = self.env.cr.fetchone()[0]
        return address is None or ipaddress.ip_interface(address).ip.is_loopback

    # [@ANCHOR: COMM_pg_optimize_wizard_hardware]
    def _hardware(self):
        """(RAM in GB, CPU cores, note) of the database server, when Odoo and PostgreSQL share a machine.

        PostgreSQL does not report the RAM or cores of its host, so they are read from this machine, and only when the
        connection is local (a Unix socket, which has no server address, or a loopback address). Otherwise the
        administrator is asked, with placeholders filled in."""
        ram_gb = cores = 0
        if self._server_is_local():
            cores = os.cpu_count() or 0
            try:
                with open("/proc/meminfo") as meminfo:
                    kb = int(meminfo.readline().split()[1])  # "MemTotal:  16384000 kB"
                ram_gb = max(1, round(kb / 1024 / 1024))
            except (OSError, ValueError, IndexError):
                ram_gb = 0
        if ram_gb and cores:
            return ram_gb, cores, _("RAM and cores were read from this server, which also runs PostgreSQL.")
        return 8, 4, _(
            "The database server's RAM and cores could not be read from here. 8 GB and 4 cores are placeholders: "
            "enter the real values."
        )

    # [@ANCHOR: COMM_pg_optimize_wizard_default_max_connections]
    def _default_max_connections(self):
        self.env.cr.execute("SELECT current_setting('max_connections')::int")
        return self.env.cr.fetchone()[0]

    ram_gb = fields.Integer(
        string="Total Server RAM (GB)", required=True, default=lambda self: self._hardware()[0]
    )
    cpu_cores = fields.Integer(
        string="Total CPU Cores", required=True, default=lambda self: self._hardware()[1]
    )
    hardware_note = fields.Char(
        string="Hardware", readonly=True, default=lambda self: self._hardware()[2]
    )
    storage_type = fields.Selection(
        [("ssd", "SSD / NVMe"), ("hdd", "Traditional HDD")],
        required=True,
        default="ssd",
    )
    max_connections = fields.Integer(
        string="Max Connections",
        required=True,
        default=lambda self: self._default_max_connections(),
        help="Pre-filled with the server's current max_connections.",
    )
    state = fields.Selection([("input", "Input"), ("manual", "Manual")], default="input")
    manual_sql = fields.Text(string="SQL to run", readonly=True)
    manual_conf = fields.Text(string="Or add to postgresql.conf", readonly=True)

    # [@ANCHOR: COMM_pg_optimize_wizard_compute_settings]
    def _compute_settings(self):
        """The tuning values (name -> text) for the entered hardware."""
        shared_buffers_mb = int((self.ram_gb * 1024) * 0.25)
        effective_cache_mb = int((self.ram_gb * 1024) * 0.75)
        maintenance_work_mem_mb = min(1024, int((self.ram_gb * 1024) * 0.05))
        work_mem_mb = max(4, int(((self.ram_gb * 1024) * 0.25) / self.max_connections))
        random_page_cost = 1.1 if self.storage_type == "ssd" else 4.0
        max_worker_processes = self.cpu_cores
        max_parallel_workers = max(2, int(self.cpu_cores / 2))
        return {
            "shared_buffers": f"{shared_buffers_mb}MB",
            "effective_cache_size": f"{effective_cache_mb}MB",
            "maintenance_work_mem": f"{maintenance_work_mem_mb}MB",
            "work_mem": f"{work_mem_mb}MB",
            "max_worker_processes": str(max_worker_processes),
            "max_parallel_workers_per_gather": str(max_parallel_workers),
            "max_parallel_workers": str(max_worker_processes),
            "random_page_cost": str(random_page_cost),
            "max_connections": str(self.max_connections),
        }

    # [@ANCHOR: COMM_pg_optimize_wizard_can_alter_system]
    def _can_alter_system(self, param):
        """Whether the Odoo database role may run ALTER SYSTEM SET for `param`.

        PostgreSQL 15 and later can grant ALTER SYSTEM per parameter; before that only a superuser may."""
        cr = self.env.cr
        cr.execute("SELECT current_setting('server_version_num')::int")
        if cr.fetchone()[0] >= 150000:
            cr.execute("SELECT has_parameter_privilege(current_user, %s, 'ALTER SYSTEM')", (param,))
        else:
            cr.execute("SELECT rolsuper FROM pg_roles WHERE rolname = current_user")
        return bool(cr.fetchone()[0])

    # [@ANCHOR: COMM_pg_optimize_wizard_can_reload]
    def _can_reload(self):
        self.env.cr.execute("SELECT has_function_privilege(current_user, 'pg_reload_conf()', 'EXECUTE')")
        return bool(self.env.cr.fetchone()[0])

    @public_rpc
    def action_apply_optimizations(self):
        # [@ANCHOR: COMM_pg_optimize_wizard]

        # # Verified by [@ANCHOR: COMM_pg_optimize_wizard]
        if self.ram_gb <= 0 or self.cpu_cores <= 0 or self.max_connections <= 0:
            raise UserError(_("RAM, CPU and Max Connections must be greater than zero."))

        settings = self._compute_settings()
        allowed = {param: val for param, val in settings.items() if self._can_alter_system(param)}
        reload_allowed = self._can_reload()

        if allowed:
            written = []
            try:
                with self.env.registry.cursor() as alter_cr:
                    # (Not named `cr`: Odoo's translation looks for a local named cr and would use this one.)
                    # ALTER SYSTEM cannot run inside a transaction block, and an Odoo cursor always opens one (as Odoo's own
                    # database service does for CREATE DATABASE, it takes the connection out of transaction mode first).
                    alter_cr._cnx.autocommit = True
                    for param, val in allowed.items():
                        # CRITICAL: AST-compliant parameterized execution for ALTER SYSTEM
                        query = sql.SQL("ALTER SYSTEM SET {} = {}").format(
                            sql.Identifier(param), sql.Literal(val)
                        )
                        alter_cr.execute(query)
                        written.append(param)
                    if reload_allowed:
                        alter_cr.execute("SELECT pg_reload_conf()")
            except psycopg2.Error as error:
                # The settings are applied one by one, so say which are already in postgresql.auto.conf.
                failed = next((p for p in allowed if p not in written), None)
                raise UserError(
                    _(
                        "PostgreSQL refused %(step)s: %(error)s. Already written to postgresql.auto.conf: %(written)s.",
                        step=_("to set %s", failed) if failed else _("to reload its configuration"),
                        error=(error.pgerror or str(error)).strip(),
                        written=", ".join(written) or _("nothing"),
                    )
                ) from error

        manual = {param: val for param, val in settings.items() if param not in allowed}
        if manual or not reload_allowed:
            # The role may not change these settings (the normal case for an Odoo role that is not a superuser, and on
            # managed PostgreSQL): hand the administrator the exact statements instead of failing.
            lines = [f"ALTER SYSTEM SET {param} = '{val}';" for param, val in manual.items()]
            if not reload_allowed:
                lines.append("SELECT pg_reload_conf();")
            self.write(
                {
                    "state": "manual",
                    "manual_sql": "\n".join(lines),
                    "manual_conf": "\n".join(f"{param} = '{val}'" for param, val in manual.items()),
                }
            )
            return {
                "type": "ir.actions.act_window",
                "res_model": "pg.optimize.wizard",
                "res_id": self.id,
                "view_mode": "form",
                "target": "new",
            }

        return {
            "type": "ir.actions.client",
            "tag": "display_notification",
            "params": {
                "title": _("Optimizations Applied"),
                "message": _(
                    "Configuration written to postgresql.auto.conf. NOTE: Parameters like shared_buffers and max_connections require a full PostgreSQL service restart to take effect."
                ),
                "type": "warning",
                "sticky": True,
            },
        }


# [@ANCHOR: database_management_pg_config_pg_ha_wizard]
class PgHaWizard(models.TransientModel):
    _name = "pg.ha.wizard"
    _description = "High Availability Failover Wizard"
    name = fields.Char(string="Name", default=lambda self: self._description)

    cluster_name = fields.Char(
        string="Cluster Name", required=True, default="pg_cluster"
    )
    primary_ip = fields.Char(
        string="Primary Node IP", required=True, default="10.0.0.1"
    )
    secondary_ip = fields.Char(
        string="Secondary Node IP", required=True, default="10.0.0.2"
    )
    etcd_hosts = fields.Char(
        string="Etcd Hosts",
        required=True,
        default="etcd:2379",
        help="Comma-separated list of etcd hosts (e.g., 10.0.0.1:2379,10.0.0.2:2379)",
    )
    replication_user = fields.Char(
        string="Replication User", required=True, default="replicator"
    )
    replication_pass = fields.Char(
        string="Replication Password",
        required=True,
        default=lambda self: secrets.token_urlsafe(24),
    )
    superuser_user = fields.Char(
        string="Superuser Name", required=True, default="postgres"
    )
    superuser_pass = fields.Char(
        string="Superuser Password",
        required=True,
        default=lambda self: secrets.token_urlsafe(24),
        help="Must differ from the replication password: the replication role can only stream WAL, the superuser can do anything.",
    )
    data_dir = fields.Char(
        string="PostgreSQL Data Directory",
        required=True,
        default="/var/lib/postgresql/data",
        help="Absolute path of the data directory on the database nodes (Debian and Ubuntu packages use "
        "/var/lib/postgresql/<version>/main, the official Docker image /var/lib/postgresql/data, Red Hat "
        "/var/lib/pgsql/<version>/data). Patroni initialises and manages it.",
    )
    local_trust = fields.Boolean(
        string="Trust local socket logins",
        default=False,
        help="Off (default): every login, including the local Unix socket, needs its password (scram-sha-256). "
        "On: any local operating-system user can connect to PostgreSQL on a node without a password. Only for a node "
        "that nobody but the database administrator can log in to.",
    )

    state = fields.Selection(
        [("input", "Input"), ("generated", "Generated")], default="input"
    )
    patroni_primary = fields.Text(string="Primary Patroni YAML", readonly=True)
    patroni_secondary = fields.Text(string="Secondary Patroni YAML", readonly=True)
    pgbouncer_ini = fields.Text(string="PgBouncer INI", readonly=True)

    # [@ANCHOR: COMM_pg_ha_wizard_validate_inputs]
    def _validate_inputs(self):
        for address, label in ((self.primary_ip, _("Primary")), (self.secondary_ip, _("Secondary"))):
            try:
                parsed = ipaddress.ip_address(address)
            except ValueError:
                raise UserError(_("Invalid %s Node IP format.", label))
            if parsed.version != 4:
                # The templates write "<ip>:8008"; an IPv6 literal would need brackets.
                raise UserError(_("The %s Node IP must be an IPv4 address.", label))
        if ipaddress.ip_address(self.primary_ip) == ipaddress.ip_address(self.secondary_ip):
            # Two nodes on one address would listen on the same ports and both claim to be the cluster.
            raise UserError(_("The Primary and Secondary Node IP must be different addresses."))
        if not self.replication_pass or len(self.replication_pass) < 8:
            raise UserError(
                _("Replication Password must be at least 8 characters long.")
            )
        if not self.superuser_pass or len(self.superuser_pass) < 8:
            raise UserError(
                _("Superuser Password must be at least 8 characters long.")
            )
        # Each password goes into the generated YAML, so each must survive it unchanged (see the checks below); and they must differ.
        for password, label in (
            (self.replication_pass, _("Replication Password")),
            (self.superuser_pass, _("Superuser Password")),
        ):
            pw = password
            yaml_unsafe_leading_chars = "`@%&*!|>'\",[{]}#"
            if (
                re.search(r"[\x00-\x1f\x7f]", pw)
                or re.search(r":(\s|$)", pw)
                or re.search(r"\s#", pw)
                or pw != pw.strip()
                # A leading "- " or "? " is a YAML sequence/key indicator and fails the parse; leading
                # whitespace is silently dropped, so the config would carry a different password.
                or re.match(r"[-?](\s|$)", pw)
                or pw[0] in yaml_unsafe_leading_chars
            ):
                raise UserError(
                    _(
                        "%s contains characters that would break the "
                        "generated YAML configuration (control characters, trailing "
                        "whitespace, ': ' or ' #' sequences, or certain leading special "
                        "characters). Please choose a different password."
                    )
                    % label
                )
        if self.superuser_pass == self.replication_pass:
            raise UserError(
                _("The Superuser Password and the Replication Password must be different.")
            )

        alnum_pattern = re.compile(r"^[a-zA-Z0-9_]+\Z")
        if not self.cluster_name or not alnum_pattern.match(self.cluster_name):
            raise UserError(_("Invalid cluster name. Must be alphanumeric."))
        if (
            not self.data_dir
            or not re.match(r"^/[a-zA-Z0-9_.+/-]+\Z", self.data_dir)
            or ".." in self.data_dir.split("/")
        ):
            raise UserError(_("Invalid data directory. Must be an absolute path without spaces or '..'."))
        if not self.superuser_user or not alnum_pattern.match(self.superuser_user):
            raise UserError(_("Invalid superuser name. Must be alphanumeric."))
        if not self.replication_user or not alnum_pattern.match(self.replication_user):
            raise UserError(_("Invalid replication user name. Must be alphanumeric."))

        # YAML-injection guard: `etcd_hosts` is interpolated unescaped
        # into the same generated YAML (`etcd: {etcd_config}`), so it must be
        # validated -- the same injection class as
        # replication_pass above, just on a field with no length/complexity
        # check to even partially mask the gap. Restrict to the documented
        # format (comma-separated host:port pairs, per the field's own help
        # text) so no character that could alter the YAML structure reaches
        # the template.
        etcd_host_pattern = re.compile(
            r"^[a-zA-Z0-9_.-]+:[0-9]+(,[a-zA-Z0-9_.-]+:[0-9]+)*\Z"
        )
        if not self.etcd_hosts or not etcd_host_pattern.match(self.etcd_hosts):
            raise UserError(
                _(
                    "Invalid Etcd Hosts format. Expected comma-separated "
                    "host:port pairs (e.g., 10.0.0.1:2379,10.0.0.2:2379)."
                )
            )

    @public_rpc
    def action_generate(self):
        # [@ANCHOR: COMM_pg_ha_wizard]

        # # Verified by [@ANCHOR: COMM_pg_ha_wizard]
        self._validate_inputs()

        # A double-quoted scalar (JSON strings are valid YAML) keeps "00123456" or "12:34:56" a string; plain, YAML 1.1 reads them as numbers.
        replication_scalar = json.dumps(self.replication_pass)
        superuser_scalar = json.dumps(self.superuser_pass)
        # scram-sha-256 everywhere: md5 is deprecated and PostgreSQL 14 and later hash passwords with SCRAM by default.
        # Trust is used only for the local Unix socket and only when the administrator ticked the box.
        local_method = "trust" if self.local_trust else "scram-sha-256"
        pg_hba = f"""  pg_hba:
    - local all all {local_method}
    - host replication {self.replication_user} {self.primary_ip}/32 scram-sha-256
    - host replication {self.replication_user} {self.secondary_ip}/32 scram-sha-256
    - host all {self.superuser_user} {self.primary_ip}/32 scram-sha-256
    - host all {self.superuser_user} {self.secondary_ip}/32 scram-sha-256"""

        etcd_config = (
            "host: " + self.etcd_hosts
            if "," not in self.etcd_hosts
            else "hosts: [" + self.etcd_hosts + "]"
        )

        self.patroni_primary = f"""scope: {self.cluster_name}
namespace: /db/
name: node1
restapi:
  listen: {self.primary_ip}:8008
  connect_address: {self.primary_ip}:8008
etcd:
  {etcd_config}
bootstrap:
  dcs:
    ttl: 30
    loop_wait: 10
  initdb:
    - auth-host: scram-sha-256
    - auth-local: {local_method}
    - encoding: UTF8
    - data-checksums
postgresql:
  listen: {self.primary_ip}:5432
  connect_address: {self.primary_ip}:5432
  data_dir: {self.data_dir}
{pg_hba}
  authentication:
    replication:
      username: {self.replication_user}
      password: {replication_scalar}
    superuser:
      username: {self.superuser_user}
      password: {superuser_scalar}"""

        self.patroni_secondary = f"""scope: {self.cluster_name}
namespace: /db/
name: node2
restapi:
  listen: {self.secondary_ip}:8008
  connect_address: {self.secondary_ip}:8008
etcd:
  {etcd_config}
postgresql:
  listen: {self.secondary_ip}:5432
  connect_address: {self.secondary_ip}:5432
  data_dir: {self.data_dir}
{pg_hba}
  authentication:
    replication:
      username: {self.replication_user}
      password: {replication_scalar}
    superuser:
      username: {self.superuser_user}
      password: {superuser_scalar}"""

        self.pgbouncer_ini = f"""[databases]
* = host={self.primary_ip} port=5432 auth_user=pgbouncer

[pgbouncer]
listen_port = 6432
listen_addr = *
auth_type = scram-sha-256
auth_file = /etc/pgbouncer/userlist.txt
pool_mode = transaction
max_client_conn = 1000
default_pool_size = 20
"""

        self.state = "generated"
        return {
            "type": "ir.actions.act_window",
            "res_model": "pg.ha.wizard",
            "res_id": self.id,
            "view_mode": "form",
            "target": "new",
        }
