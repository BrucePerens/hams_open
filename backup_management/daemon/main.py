#!/usr/bin/env python3
# -*- coding: utf-8 -*-
# Copyright © Bruce Perens K6BP. All Rights Reserved.
# SPDX-License-Identifier: AGPL-3.0-or-later
import os
import sys
import json
import time
import shutil
import pika
import subprocess
import http.client
import socket
import urllib.request
import urllib.error
import logging
import re
import queue
import threading

# Reports an uncaught exception to the Odoo exception tickets (Helpdesk > Server Exceptions) and raises it again.
# hams_helpdesk/daemon/exception_reporter.py is copied flat to /opt/hams/daemons by deploy_to_production.py --sync-daemons
# (DAEMON_SHARED_FILES) and found through PYTHONPATH=/opt/hams/daemons in backup.worker.service. A missing helper is a
# deployment fault and stops the worker at start (the burn-list linter forbids a soft ImportError fallback); the helper
# itself never lets a reporting failure stop the worker.
from exception_reporter import reporting_failures


# [@ANCHOR: backup_management_main_no_redirect]
class _NoRedirect(urllib.request.HTTPRedirectHandler):
    """Refuses every redirect. urllib copies all request headers, the credential included, to wherever a 3xx answer
    points; a refused redirect surfaces as the HTTPError of the 3xx status."""

    # [@ANCHOR: backup_management:no_redirect]
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


_OPENER = urllib.request.build_opener(_NoRedirect)
UNIX_URL_PREFIX = "unix://"


# [@ANCHOR: backup_management:unix_opener]
# Verified by [@ANCHOR: backup_management:test_a_unix_url_reaches_odoo_over_the_socket]
def _opener_for(url):
    """`(opener, base)` for `url`. `unix:///run/odoo/rpc.sock` (the RPC guard's Unix socket) gives an opener that sends
    every request over that socket (no redirects, no proxies) and the base `http://unix-socket`; any other URL gives
    the plain no-redirect opener and itself."""
    if not url.startswith(UNIX_URL_PREFIX):
        return _OPENER, url
    socket_path = url[len(UNIX_URL_PREFIX):]
    def connect(host, timeout):
        sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        try:
            sock.settimeout(timeout)
            sock.connect(socket_path)
        except OSError as error:
            sock.close()
            raise urllib.error.URLError(error) from error  # like a refused TCP connection
        connection = http.client.HTTPConnection("unix-socket", timeout=timeout)
        connection.sock = sock  # http.client only connects by itself when it has no socket
        return connection

    handler = urllib.request.HTTPHandler()
    handler.http_open = lambda req: handler.do_open(connect, req)
    return urllib.request.build_opener(_NoRedirect, urllib.request.ProxyHandler({}), handler), "http://unix-socket"


logging.basicConfig(
    level=logging.INFO, format="%(asctime)s - [BACKUP_WORKER] - %(message)s"
)
logger = logging.getLogger("backup_worker")

ODOO_HOST = os.environ.get("ODOO_HOST", "odoo")
ODOO_URL = os.environ.get("ODOO_URL", f"http://{ODOO_HOST}:8069").rstrip("/")
ODOO_DB = os.environ.get("DB_NAME", "odoo")
ODOO_USER = "backup_service_internal"
# This must read ODOO_RPC_KEY, not ODOO_SERVICE_PASSWORD, which is a name nothing ever writes
# (reading it left this daemon's own JSON-2 API calls back to Odoo always failing with
# "401: Invalid apikey", even right after a successful key rotation). Every other
# daemon in this codebase that calls Odoo (zero_sudo/daemon/json_rpc_client.py, for example) reads
# ODOO_RPC_KEY, which is what daemon_key_manager's own
# _write_secure_env_file() actually writes to every daemon's env file -- this was the one daemon
# using a name of its own that nothing produced, so ODOO_PASS was always the empty-string
# default, silently, regardless of how many times the real key got rotated. This exact gap was
# invisible to this file's own test suite because every one of those tests manually read the
# real ODOO_RPC_KEY= line out of the env file and translated it into ODOO_SERVICE_PASSWORD before
# injecting it into the subprocess's environment -- a compensating step in the tests, not
# something main.py itself ever did. Matches the RMQ_USER/RMQ_PASS fix immediately above this
# constant, the same pattern as the RMQ_USER/RMQ_PASS names above.
ODOO_PASS = os.environ.get("ODOO_RPC_KEY", "")  # Tested by [@ANCHOR: backup_management:COMM_test_backup_worker_real]

RABBITMQ_HOST = os.environ.get("RABBITMQ_HOST", "rabbitmq")
# Matches the RMQ_USER/RMQ_PASS keys infrastructure.py's rabbitmq.env
# actually provisions -- the previous RABBITMQ_USER/RABBITMQ_PASS names
# never matched, so a real deployment's credentials were never read at
# all and this daemon always silently connected as guest/guest.
RMQ_USER = os.environ.get("RMQ_USER")
RMQ_PASS = os.environ.get("RMQ_PASS")  # Tested by [@ANCHOR: backup_management:COMM_test_backup_worker_real]

# This daemon's own systemd unit (backup.worker.service) runs as `odoo` with
# NoNewPrivileges=true and ProtectSystem=strict (MASTER_01 ADR, "OS-Level
# Daemon Restriction") -- as deployed on hams1. NoNewPrivileges
# makes an in-process `sudo`/setuid escalation to `postgres` mechanically
# impossible (that is exactly what the directive exists to block), and
# PostgreSQL's own data directory is 0700 postgres:postgres, so a real
# `pgbackrest backup` genuinely cannot run as `odoo` at all. See
# _run_pgbackrest_via_sidecar()'s own docstring for the real fix: delegate to
# a separate, unsandboxed, postgres-owned sidecar systemd unit via a spool
# directory, the same "airgapped spooling" shape the ADR already mandates for
# privileged hardware telemetry.
PGBACKREST_SPOOL_DIR = os.environ.get("PGBACKREST_SPOOL_DIR", "/opt/hams/backup_requests")
# Must exceed the sidecar's own run timeout (pgbackrest_sidecar.PGBACKREST_RUN_TIMEOUT, 4 h): the sidecar kills a hung pgbackrest and
# writes a result, so this worker should wait for that result, not give up on a slow backup (longest seen 53 min) that is still running.
PGBACKREST_SIDECAR_TIMEOUT = int(os.environ.get("PGBACKREST_SIDECAR_TIMEOUT", str(4 * 3600 + 600)))
PGBACKREST_SIDECAR_POLL_INTERVAL = float(os.environ.get("PGBACKREST_SIDECAR_POLL_INTERVAL", "2"))
_STANZA_RE = re.compile(r"^[a-zA-Z0-9_]+\Z")


# [@ANCHOR: backup_management:COMM_require_rabbitmq_credentials]
def _require_rabbitmq_credentials():
    # This daemon executes backup and restore commands with real filesystem
    # access -- it must never silently connect to RabbitMQ as the
    # well-known "guest"/"guest" default. Fail loudly instead, the same
    # way distributed_redis_cache's HMAC secret check refuses to fall
    # back to a hardcoded, publicly-known secret.
    if not RMQ_USER or not RMQ_PASS:
        raise RuntimeError(
            "RMQ_USER and RMQ_PASS must both be set -- refusing to "
            "fall back to the well-known 'guest'/'guest' default "
            "credentials."
        )


# [@ANCHOR: backup_management_main_odoo_apierror]
class OdooAPIError(Exception):
    """Custom exception for Odoo JSON-2 API failures."""


# [@ANCHOR: backup_management:odoo_unavailable_error]
# Verified by [@ANCHOR: backup_management:test_job_that_cannot_be_reported_is_requeued]
class OdooUnavailableError(OdooAPIError):
    """Odoo could not be reached, or refused this worker's credentials (HTTP 401/403, 5xx, connection error).
    A failure of that kind says nothing about the job, so a job whose result could not be recorded because of it is
    put back on the queue rather than dropped. Documented in backup_management/README.md ("Jobs that cannot be reported")."""


# Seconds the consumer waits after it puts a job back on the queue, so an Odoo outage or a bad key is retried
# every 20 seconds and not in a tight loop (one message at a time, prefetch 1). Below RabbitMQ's heartbeat timeout.
REQUEUE_DELAY_SECONDS = 20

# A runaway command must not grow the worker's memory without bound: the output it keeps is capped (the job row in Odoo
# has the same cap, backup.job.OUTPUT_LOG_MAX_CHARS). The last 500 characters are kept apart for the failure message.
LOG_BUFFER_MAX_CHARS = 50_000_000  # above any real kopia snapshot list the sync parses
LOG_BUFFER_LIMIT_NOTE = "\n[output limit reached; the rest is dropped]"


# [@ANCHOR: backup_management:append_capped]
# Verified by [@ANCHOR: backup_management:test_append_capped_keeps_the_head_and_adds_one_note]
def _append_capped(buffer, chunk):
    room = LOG_BUFFER_MAX_CHARS - len(buffer)
    if room <= 0:
        return buffer
    if len(chunk) <= room:
        return buffer + chunk
    return buffer + chunk[:room] + LOG_BUFFER_LIMIT_NOTE


RESTORE_BASE = "/var/lib/odoo/backups"
RESTORE_KEEP_DAYS = 7


# [@ANCHOR: backup_management:COMM_prune_old_restores]
# Verified by [@ANCHOR: backup_management:COMM_test_prune_old_restores]
def _prune_old_restores(base=RESTORE_BASE, keep_days=RESTORE_KEEP_DAYS):
    """Remove restore_<job id> directories under base that were last modified more than keep_days ago, so restored
    copies do not accumulate. Called before each kopia restore. Symlinks and anything not named restore_* are left alone."""
    limit = time.time() - keep_days * 86400
    try:
        names = os.listdir(base)
    except OSError:
        return
    for name in names:
        path = os.path.join(base, name)
        if name.startswith("restore_") and os.path.isdir(path) and not os.path.islink(path) and os.path.getmtime(path) < limit:
            shutil.rmtree(path, ignore_errors=True)


# [@ANCHOR: backup_management:COMM_strip_endpoint_scheme]
# Verified by [@ANCHOR: backup_management:COMM_test_strip_endpoint_scheme]
def _strip_endpoint_scheme(endpoint_url):
    """
    Normalize an admin-entered endpoint_url (e.g. from Backblaze B2's own
    docs, which give "https://s3.us-west-002.backblazeb2.com") into the
    bare host kopia's own --endpoint flag requires.

    Verified against the real kopia 0.23.1 binary on this box: a scheme
    prefix makes `kopia repository connect s3 --endpoint=https://...` fail
    outright with "can't connect to storage: unable to create client:
    Endpoint url cannot have fully qualified paths." pgbackrest's own
    --repo1-s3-endpoint tolerates a scheme prefix (verified separately),
    but we strip it there too for consistency between the two engines.

    Returns (host, disable_tls) -- disable_tls is True only for an
    explicit "http://" scheme, since kopia defaults to TLS and pgbackrest's
    S3 repo driver has no plain-HTTP option at all.
    """
    if not endpoint_url:
        return "", False
    host = endpoint_url.strip()
    disable_tls = False
    if host.startswith("https://"):
        host = host[len("https://") :]
    elif host.startswith("http://"):
        host = host[len("http://") :]
        disable_tls = True
    return host.rstrip("/"), disable_tls


# Where per-backup.config kopia repository-connection state (repository.config
# files) is kept. One file per config_id -- NOT kopia's single global default
# config path -- because this worker serves many backup.config records, each
# potentially pointing at a different S3/B2 bucket with different
# credentials; sharing one global kopia config would make every job silently
# operate against whichever bucket a *previous* job last connected to.
_KOPIA_CONFIG_DIR = os.environ.get(
    "BACKUP_WORKER_KOPIA_CONFIG_DIR", "/var/lib/odoo/backups/.kopia-configs"
)


# A kopia connect/create against an unreachable bucket must not hold this consumer forever (it would stop heartbeating and
# every later job would wait behind it). subprocess.TimeoutExpired is a SubprocessError, which execute_job reports as a failed job.
KOPIA_REPOSITORY_TIMEOUT_SECONDS = 300


# [@ANCHOR: backup_management:kopia_config_file]
def _kopia_config_file(config_id):
    return os.path.join(_KOPIA_CONFIG_DIR, f"config_{config_id}.config")


_SECRET_ENV_NAMES = ("AWS_ACCESS_KEY_ID", "AWS_SECRET_ACCESS_KEY", "KOPIA_PASSWORD")
_SECRET_PATTERNS = (
    (re.compile(r"(?<=://)[^/\s@]*:[^/\s@]*@"), "***@"),  # userinfo of a URL
    (re.compile(r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b"), "***"),  # AWS access key id
    (re.compile(r"(?i)((?:access|secret|api)[_-]?(?:access[_-]?)?key|password|passphrase|secret|token)(\s*[=:]\s*)[^\s,;]+"), r"\1\2***"),
)


# [@ANCHOR: backup_management:redact_secrets]
# Verified by [@ANCHOR: backup_management:test_05_credentials_in_kopia_stderr_do_not_reach_the_error]
def _redact_secrets(text, env_vars):
    """Text from a tool's stderr with the credentials in it replaced: the values the worker gave it in its environment,
    URL userinfo, AWS key ids and `password=...` style assignments. This text goes to the job log and the daemon log."""
    for name in _SECRET_ENV_NAMES:
        value = env_vars.get(name)
        if value:
            text = text.replace(value, "***")
    for pattern, replacement in _SECRET_PATTERNS:
        text = pattern.sub(replacement, text)
    return text


# [@ANCHOR: backup_management:COMM_ensure_kopia_s3_repository]
# Verified by [@ANCHOR: backup_management:COMM_test_ensure_kopia_s3_repository]
def _ensure_kopia_s3_repository(config, env_vars, config_file):
    """
    Ensure a kopia repository is connected (in config_file) for this
    backup.config's S3/B2 bucket, creating it on the very first job run
    against that bucket.

    kopia has no single "connect-or-create" command, and the two don't
    overlap: `repository connect` fails against a bucket with no
    repository yet ("repository not initialized in the provided
    storage"), and `repository create` fails against a bucket that
    already has one ("found existing data in storage location") --
    verified empirically against a real local kopia 0.23.1 binary
    (filesystem backend, same repository-init code path as s3/b2) on this
    box; see daemon/test_main.py's TestKopiaEnsureS3Repository for the
    mocked-subprocess assertions built on those exact semantics. So: try
    connect first (the common case on every run after the first); only
    fall back to create when connect fails.

    kopia's own `repository connect b2` subcommand is explicitly marked
    [DEPRECATED] in this box's installed kopia (0.23.1 --help output) --
    B2 is connected here via its S3-compatible API instead (the
    task/finding's own second option), identically to any other non-AWS
    S3-compatible endpoint_url.
    """
    endpoint_host, disable_tls = _strip_endpoint_scheme(config.get("endpoint_url"))
    bucket = config.get("bucket_name") or ""
    base_args = ["--bucket", bucket]
    if endpoint_host:
        base_args += ["--endpoint", endpoint_host]
    if disable_tls:
        base_args += ["--disable-tls"]

    os.makedirs(os.path.dirname(config_file), exist_ok=True)

    connect_cmd = ["kopia", "repository", "connect", "s3"] + base_args
    connect_result = subprocess.run(
        connect_cmd, capture_output=True, text=True, env=env_vars, check=False,
        timeout=KOPIA_REPOSITORY_TIMEOUT_SECONDS,
    )
    if connect_result.returncode == 0:
        logger.info("Kopia S3/B2 repository already connected (bucket=%s)", bucket)
        return

    logger.info(
        "Kopia repository connect failed (expected on first run against "
        "bucket=%s): %s",
        bucket,
        _redact_secrets(connect_result.stderr.strip(), env_vars)[-300:],
    )

    create_cmd = ["kopia", "repository", "create", "s3"] + base_args
    create_result = subprocess.run(
        create_cmd, capture_output=True, text=True, env=env_vars, check=False,
        timeout=KOPIA_REPOSITORY_TIMEOUT_SECONDS,
    )
    if create_result.returncode != 0:
        # ValueError, not RuntimeError: execute_job's own except tuple
        # (OdooAPIError, subprocess.SubprocessError, OSError, ValueError,
        # PermissionError) is what reports this back to Odoo as a failed
        # job and acks the RabbitMQ message -- it does not catch
        # RuntimeError, which would otherwise escape uncaught.
        raise ValueError(
            f"Failed to connect to or create kopia S3/B2 repository "
            f"(bucket={bucket}): connect error: "
            f"{_redact_secrets(connect_result.stderr.strip(), env_vars)[-300:]!r}; create error: "
            f"{_redact_secrets(create_result.stderr.strip(), env_vars)[-300:]!r}"
        )
    logger.info("Kopia S3/B2 repository created (bucket=%s)", bucket)


# [@ANCHOR: backup_management:COMM_pgbackrest_s3_repo_args]
# Verified by [@ANCHOR: backup_management:COMM_test_pgbackrest_s3_repo_args]
def _pgbackrest_s3_repo_args(config, target_path):
    """
    Real, non-secret pgbackrest S3/B2-repo CLI flags for this
    backup.config. access_key/secret_key are deliberately NOT built into
    this argv: pgbackrest's own CLI refuses --repo1-s3-key and
    --repo1-s3-key-secret outright ("ERROR: option 'repo1-s3-key' is not
    allowed on the command-line -- HINT: this option could expose secrets
    in the process list"), verified against the real pgbackrest 2.59.1
    binary on this box. They're threaded through PGBACKREST_REPO1_S3_KEY /
    PGBACKREST_REPO1_S3_KEY_SECRET env vars instead (also verified against
    the real binary), matching this file's existing KOPIA_PASSWORD
    env-var pattern for the same reason: keeping secrets out of the
    `logger.info("Executing: %s", ...)` argv log line below.

    storage_type == "b2" also lands here: pgbackrest has no native B2 repo
    type, so B2 is addressed via its S3-compatible API and endpoint_url,
    same as kopia.
    """
    endpoint_host, _disable_tls = _strip_endpoint_scheme(config.get("endpoint_url"))
    args = [
        "--repo1-type=s3",
        f"--repo1-s3-bucket={config.get('bucket_name') or ''}",
    ]
    if endpoint_host:
        args.append(f"--repo1-s3-endpoint={endpoint_host}")
    # backup.config now has a dedicated, optional "region" field
    # (models/backup_config.py), wired into this payload's "region" key.
    # "us-east-1" remains the fallback when it's left unset: the common
    # S3-compatible-provider placeholder, which works for AWS S3 and for
    # B2 (B2's S3-compatible API does not validate SigV4 region against
    # the endpoint host). A provider that does enforce region/endpoint
    # agreement can now set the real region on the config instead of
    # needing a code change.
    args.append(f"--repo1-s3-region={config.get('region') or 'us-east-1'}")
    # No dedicated bucket-prefix/path field exists either; keying the
    # in-bucket path off target_path (the pgbackrest stanza name, already
    # validated elsewhere to ^[a-zA-Z0-9_]+$) keeps configs that share one
    # bucket from colliding, without inventing a new payload field.
    args.append(f"--repo1-path=/{target_path}")
    return args


# [@ANCHOR: backup_management:_pgbackrest_repo_number]
def _pgbackrest_repo_number(config):
    """
    The pgBackRest repository number (repoN) this backup.config selects from
    /etc/pgbackrest/pgbackrest.conf, or 0 for the legacy behaviour (the
    daemon describes repo1 itself from the config's own bucket/path fields).

    A non-zero number means the repository is defined only in pgbackrest.conf
    on the host (this is how an encrypted repository is used: its cipher
    passphrase must never travel on a command line or in this payload).
    pgBackRest requires --repo for `backup` when more than one repository is
    configured (https://pgbackrest.org/user-guide.html#multi-repo).
    """
    raw = config.get("pgbackrest_repo") or 0
    if isinstance(raw, bool) or (isinstance(raw, float) and not raw.is_integer()):
        raise ValueError(f"Invalid pgbackrest_repo: {raw!r}")
    try:
        number = int(raw)
    except (TypeError, ValueError):
        raise ValueError(f"Invalid pgbackrest_repo: {raw!r}") from None
    if not 0 <= number <= 256:
        raise ValueError(f"Invalid pgbackrest_repo: {raw!r}")
    return number


# A pgbackrest operation this daemon cannot perform itself (needs real
# filesystem access to PostgreSQL's own 0700 postgres-owned data directory)
# and must delegate to the privileged sidecar instead. Only "backup" today --
# "info" (read-only, used by sync_snapshots) already works fine as odoo, and
# "restore" is deliberately left a manual admin operation (see this file's
# own to-do history); adding it here later means teaching
# hams-pgbackrest-backup.service's own argv validation about it too.
_PGBACKREST_PRIVILEGED_OPS = ("backup", "info")


# [@ANCHOR: backup_management:describe_command]
# Verified by [@ANCHOR: backup_management:test_describe_command_gives_the_program_and_an_argument_count_only]
def _describe_command(cmd):
    """What a log line says about a command: the program's base name and how many arguments it has, never the arguments (a
    command line can carry a secret and the log outlives the process)."""
    return f"{os.path.basename(str(cmd[0]))} with {len(cmd) - 1} argument(s)"


def _pgbackrest_requires_sidecar(cmd):
    # [@ANCHOR: backup_management:COMM_pgbackrest_requires_sidecar]
    # Verified by [@ANCHOR: backup_management:COMM_test_pgbackrest_requires_sidecar]
    return bool(cmd) and cmd[0] == "pgbackrest" and len(cmd) > 1 and cmd[1] in _PGBACKREST_PRIVILEGED_OPS


# [@ANCHOR: backup_management:COMM_pgbackrest_privileged_sidecar]
# Verified by [@ANCHOR: backup_management:COMM_test_run_pgbackrest_via_sidecar]
def _run_pgbackrest_via_sidecar(cmd, config, job_id, channel=None):
    """
    Runs a privileged pgbackrest operation (currently just "backup") without
    this daemon ever holding postgres/root filesystem access itself.

    `channel` (the real pika `BlockingChannel` `execute_job()` is consuming
    on) is optional only for this function's own unit tests, which have no
    real RabbitMQ connection to service -- `execute_job()`'s own real call
    site always passes it. See the polling loop below for why a real
    channel is load-bearing, not cosmetic.

    backup.worker.service runs as `odoo` with NoNewPrivileges=true and
    ProtectSystem=strict (MASTER_01 ADR section 6, "OS-Level Daemon
    Restriction") -- as deployed on hams1
    (`systemctl cat backup.worker.service`). NoNewPrivileges blocks any
    setuid-gaining escalation from inside this process, including `sudo`,
    and PostgreSQL's own data directory is 0700 postgres:postgres, so a real
    backup cannot run as `odoo` regardless. Rather than loosen this daemon's
    own sandbox (the ADR's whole point) or grant it a broad, standing
    `sudo` grant, the real privileged operation runs in a separate,
    unsandboxed, postgres-owned sidecar (hams-pgbackrest-backup.service),
    the same "airgapped spooling" shape MASTER_01 section 6 already mandates
    for privileged hardware telemetry (a sidecar writes a spool file an
    unprivileged daemon reads) -- mirrored here with the roles reversed:
    this (unprivileged) daemon writes the request, the privileged sidecar
    writes the result.

    Protocol: write a request JSON (the exact argv plus any S3/B2 secret
    env vars -- never written into this daemon's own log) into
    PGBACKREST_SPOOL_DIR, which this daemon owns (0700 odoo:odoo) and the
    sidecar (running as root before its own internal `runuser -u postgres`)
    can read regardless of that mode. A `hams-pgbackrest-backup.path` unit
    notices the new file and starts the sidecar service, which validates
    the request again on its own side (never trust the other side of a
    privilege boundary -- the same posture this file's own restore_cmd
    branch already takes), runs it, writes a result JSON back into the same
    directory, and deletes the request (shortening the secret's lifetime on
    disk). This function polls for that result.

    **Heartbeats must be serviced during the wait.** A real backup
    (several minutes of wall-clock time) completes successfully in the
    sidecar, but if `execute_job()`'s own RabbitMQ connection dies with
    `pika.exceptions.StreamLostError` meanwhile, the worker never gets to
    report success back to Odoo, so the job is reprocessed from scratch on
    reconnect, over and over, producing a duplicate full backup upload every
    14-15 minutes, with `backup.snapshot` staying empty the whole time. That
    is what a bare `time.sleep(PGBACKREST_SIDECAR_POLL_INTERVAL)` in the
    polling loop below does, because it never calls back into pika at all --
    `BlockingConnection`'s own heartbeat
    processing happens only between `on_message_callback` invocations, not
    during one, so a callback that blocks for minutes (this one, waiting on
    a multi-minute backup) starves the connection's heartbeat and the
    broker eventually resets it. `channel.connection.process_data_events()`
    is pika's own documented mechanism for exactly this ("if your
    application maintains a long-lived connection, this method should be
    called periodically in order to respond to heartbeats") -- used below
    in place of a bare sleep, so the connection stays alive for the whole
    wait, `execute_job()`'s own eventual `basic_ack()` succeeds normally,
    and the job is never reprocessed after a success it already achieved.

    Tested by [@ANCHOR: backup_management:COMM_test_pgbackrest_sidecar]
    """
    stanza = None
    for part in cmd:
        if part.startswith("--stanza="):
            stanza = part.split("=", 1)[1]
    if not stanza or not _STANZA_RE.match(stanza):
        raise ValueError(f"Refusing to delegate pgbackrest backup with invalid stanza: {stanza!r}")

    os.makedirs(PGBACKREST_SPOOL_DIR, exist_ok=True)
    request_path = os.path.join(PGBACKREST_SPOOL_DIR, f"request-{job_id}.json")
    result_path = os.path.join(PGBACKREST_SPOOL_DIR, f"result-{job_id}.json")
    tmp_path = request_path + f".tmp-{os.getpid()}"

    secret_env = {}
    # Only the legacy mode, where this daemon describes repo1 itself from the config row, needs the
    # key in the environment. A host-defined repository (pgbackrest_repo != 0) keeps its own key in
    # pgbackrest.conf; forwarding PGBACKREST_REPO1_S3_KEY there makes pgBackRest see a repo1 that
    # the file does not define and refuse --repo=2 ("key '2' is not valid for 'repo' option"), which
    # happens once repo1 is removed from pgbackrest.conf.
    if config.get("storage_type") in ("s3", "b2") and not _pgbackrest_repo_number(config):
        if config.get("access_key"):
            secret_env["PGBACKREST_REPO1_S3_KEY"] = config["access_key"]
        if config.get("secret_key"):
            secret_env["PGBACKREST_REPO1_S3_KEY_SECRET"] = config["secret_key"]
    request = {"cmd": cmd, "env": secret_env}

    # A stale result from an earlier, abandoned job sharing this job_id
    # (should not happen -- job ids are not reused -- but a leftover file
    # must never be mistaken for this run's own result).
    if os.path.exists(result_path):
        os.remove(result_path)

    fd = os.open(tmp_path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    try:
        with os.fdopen(fd, "w") as f:
            json.dump(request, f)
    except OSError:
        # Disk full, permission problem, etc. mid-write -- clean up the
        # partial tmp file before propagating; a leaked, never-renamed
        # tmp-*.json is otherwise harmless (the .path unit only ever
        # watches request-*.json), so this is tidiness, not a safety net.
        if os.path.exists(tmp_path):
            os.remove(tmp_path)
        raise
    os.rename(tmp_path, request_path)  # Atomic: the .path unit only ever sees a complete file.

    deadline = time.time() + PGBACKREST_SIDECAR_TIMEOUT
    while time.time() < deadline:
        if os.path.exists(result_path):
            try:
                with open(result_path) as f:
                    result = json.load(f)
            except ValueError as e:
                # Not valid JSON: report the job failed with the reason instead of raising out of the job handler.
                result = {"return_code": 1, "output": f"The pgbackrest sidecar's result file for job {job_id} is unreadable: {e}"}
            finally:
                os.remove(result_path)
            if os.path.exists(request_path):
                os.remove(request_path)
            if not isinstance(result, dict):
                return 1, f"The pgbackrest sidecar's result file for job {job_id} is not a JSON object."
            return result.get("return_code", 1), result.get("output", "")
        if channel is not None:
            # Services the RabbitMQ connection's own heartbeat while we
            # wait (see this function's own docstring) -- also acts as the
            # wait itself, same shape as time.sleep() below.
            channel.connection.process_data_events(time_limit=PGBACKREST_SIDECAR_POLL_INTERVAL)
        else:
            time.sleep(PGBACKREST_SIDECAR_POLL_INTERVAL)

    # Timed out waiting for the sidecar. Remove our own request so a sidecar
    # that finishes late doesn't silently resurrect a job this daemon has
    # already given up on and reported failed.
    if os.path.exists(request_path):
        os.remove(request_path)
    return 1, f"Timed out after {PGBACKREST_SIDECAR_TIMEOUT}s waiting for the privileged pgbackrest sidecar (hams-pgbackrest-backup.service) to produce a result."


# Keys inside a job payload dict that carry live, decrypted credentials
# (kopia_password, secret_key, access_key) -- _publish_to_worker in
# backup_config.py puts these on the wire in plaintext for the worker to
# consume, so they must never be written to this daemon's own log file.
_PAYLOAD_SECRET_KEYS = ("kopia_password", "secret_key", "access_key")


def _redact_payload(payload):
    # [@ANCHOR: backup_management:COMM_redact_payload]
    # Verified by [@ANCHOR: backup_management:COMM_test_redact_payload]
    #
    # execute_job()'s "missing job_id or engine" branch logs the payload dict,
    # and that payload is exactly the flat dict _publish_to_worker() builds,
    # which carries kopia_password, secret_key, and access_key in plaintext
    # (see the "config = payload" comment above). Logging it raw would write
    # live backup-storage and repository credentials into this daemon's own
    # log file for any malformed/incomplete message, so redact before logging
    # anything that might be this shape.
    if not isinstance(payload, dict):
        return payload
    return {
        k: ("***REDACTED***" if k in _PAYLOAD_SECRET_KEYS and v else v)
        for k, v in payload.items()
    }


# The EnvironmentFile systemd read this daemon's ODOO_RPC_KEY from at start (odoo-owned, 0600; the daemon runs as odoo).
ODOO_KEY_ENV_FILE = os.environ.get("BACKUP_WORKER_KEY_ENV_FILE", "/opt/hams/etc/keys/backup_worker.env")


# [@ANCHOR: backup_management:reload_odoo_key]
# Verified by [@ANCHOR: backup_management:test_json2_call_reloads_a_rotated_key]
def _reload_odoo_key():
    """Re-reads ODOO_RPC_KEY from ODOO_KEY_ENV_FILE into ODOO_PASS; True only when that changed the key.
    Documented in backup_management/README.md ("The worker's Odoo key")."""
    global ODOO_PASS
    try:
        with open(ODOO_KEY_ENV_FILE, encoding="utf-8") as handle:
            lines = handle.read().splitlines()
    except OSError as e:
        logger.warning("Could not re-read the Odoo key file %s: %s", ODOO_KEY_ENV_FILE, e.strerror or type(e).__name__)
        return False
    fresh = ""
    for line in lines:
        name, separator, value = line.strip().partition("=")
        if separator and name.strip() == "ODOO_RPC_KEY":
            fresh = value.strip().strip("'\"")
    if not fresh or fresh == ODOO_PASS:
        return False
    ODOO_PASS = fresh
    logger.warning("Odoo refused the API key; the key file holds a different one (rotated), now using it.")
    return True


# [@ANCHOR: backup_management:COMM_json2_call]
def _json2_call(model, method_name, svc_uid=None, **kwargs):
    # Verified by [@ANCHOR: backup_management:test_json2_call_reloads_a_rotated_key]
    payload_str = json.dumps(kwargs)

    # 2026-10-27 15:34 every daemon key was rotated; this long-running worker kept the old key it read at start and
    # got "401 Invalid apikey" on every call for nine days, so no pgbackrest backup ran (ticket 116). A 401 now
    # re-reads the key file once and sends the call again, the way zero_sudo's json_rpc_client does.
    for attempt in (1, 2):
        headers = {
            "X-Odoo-Database": ODOO_DB,
            "Content-Type": "application/json",
            "Authorization": f"Bearer {ODOO_PASS}",
        }
        if svc_uid:
            headers["X-Odoo-Service-Uid"] = str(svc_uid)
        opener, base = _opener_for(ODOO_URL)
        req = urllib.request.Request(
            f"{base}/json/2/{model}/{method_name}",
            data=payload_str.encode("utf-8"),
            headers=headers,
            method="POST",
        )
        try:
            with opener.open(req, timeout=15) as response:
                res_data = json.loads(response.read().decode("utf-8"))
                if isinstance(res_data, dict) and res_data.get("error"):
                    raise OdooAPIError(f"Odoo Error: {res_data['error']}")
                return res_data
        except urllib.error.HTTPError as e:
            if e.code == 401 and attempt == 1 and _reload_odoo_key():
                continue
            try:
                err_body = e.read().decode("utf-8")
            except UnicodeDecodeError as exc:
                logger.exception("Could not decode response body: %s", exc)
                err_body = "Could not decode response body."
            message = f"JSON-2 API HTTP Error {e.code}: {err_body}"
            if e.code in (401, 403) or e.code >= 500:
                raise OdooUnavailableError(message) from e
            raise OdooAPIError(message) from e
        except (urllib.error.URLError, OSError, http.client.HTTPException) as e:
            # Not only URLError: a timeout or reset while reading the body (Odoo restarting) is a TimeoutError or
            # ConnectionResetError, and a cut-off body an IncompleteRead; none is a URLError.
            raise OdooUnavailableError(f"JSON-2 API Connection Error: {e}") from e
        except json.JSONDecodeError as e:
            raise OdooAPIError(f"JSON-2 API Connection/Parse Error: {e}") from e


# [@ANCHOR: backup_management:narrow_write_calls]
# Verified by [@ANCHOR: backup_management:test_narrow_write_calls_fall_back_only_on_a_missing_method]
def _narrow_call(model, method_name, old_vals, svc_uid, ids, **kwargs):
    """Calls the narrow method `method_name` (it sets only what the daemon sets). Only when the server does not have it yet
    (HTTP 404: this daemon was deployed before the server) it sends the old generic `write` with `old_vals`; a refusal
    (403) or any other error is raised as it is."""
    try:
        return _json2_call(model, method_name, svc_uid=svc_uid, ids=ids, **kwargs)
    except OdooAPIError as exc:
        if isinstance(exc, OdooUnavailableError) or not str(exc).startswith("JSON-2 API HTTP Error 404:"):
            raise
        return _json2_call(model, "write", svc_uid=svc_uid, ids=ids, vals=old_vals)


# [@ANCHOR: backup_management:read_stdout_chunks]
# Verified by [@ANCHOR: backup_management:test_a_silent_command_does_not_starve_the_rabbitmq_heartbeat]
def _read_stdout_chunks(proc, channel):
    """Yields what `proc` writes to stdout, in chunks, until it closes it. While the command is silent (a kopia snapshot or
    a restore runs for minutes with no output) the channel's connection is serviced instead of blocking in read(): pika's
    BlockingConnection answers heartbeats only inside process_data_events, and a callback that blocks past the heartbeat
    window gets its connection reset by the broker, so the finished job could not be acknowledged and ran again."""
    chunks = queue.Queue()

    def pump():
        try:
            while True:
                chunk = proc.stdout.read(4096)
                if not chunk:
                    return
                chunks.put(chunk)
        finally:
            chunks.put("")

    threading.Thread(target=pump, daemon=True).start()
    while True:
        try:
            chunk = chunks.get_nowait()
        except queue.Empty:
            channel.connection.process_data_events(time_limit=1)
            continue
        if not chunk:
            return
        yield chunk


# [@ANCHOR: backup_management:COMM_test_backup_worker_real]
# Verified by [@ANCHOR: backup_management:COMM_test_execute_job_s3_b2]
def execute_job(ch, method, properties, body):
    acked = False
    result_reported = False  # the job's final state is in Odoo: nothing after that may fail it or run it again

    def ack():
        # Acknowledge the RabbitMQ message exactly once, however many paths below want to.
        nonlocal acked
        if not acked:
            ch.basic_ack(delivery_tag=method.delivery_tag)
            acked = True

    def requeue():
        # Put the message back and wait before the broker hands it out again. Never after ack().
        nonlocal acked
        if not acked:
            ch.basic_nack(delivery_tag=method.delivery_tag, requeue=True)
            acked = True
            time.sleep(REQUEUE_DELAY_SECONDS)  # audit-ignore-sleep: back-off between redeliveries of a job Odoo could not record

    try:
        try:
            payload = json.loads(body)
        except json.JSONDecodeError as e:
            decode_err_msg = """Failed to decode RabbitMQ message body: %s"""
            logger.error(decode_err_msg, e)
            ack()
            return

        job_id = payload.get("job_id")
        engine = payload.get("engine")
        target_path = payload.get("target_path")
        config_id = payload.get("config_id")
        svc_uid = payload.get("svc_uid")
        website_id = payload.get("website_id")

        if not job_id or not engine:
            logger.error(
                "Missing job_id or engine in payload: %s", _redact_payload(payload)
            )
            ack()
            return

        logger.info("Processing job %s (%s)", job_id, engine)

        _narrow_call(
            "backup.job",
            "report_state",
            {"state": "processing", "output_log": f"Starting {engine} backup...\n"},
            svc_uid,
            [job_id],
            state="processing",
            output_log=f"Starting {engine} backup...\n",
        )

        # The producer (_publish_to_worker in backup_config.py) sends every
        # field flat at the top level -- there's no nested "config" key and
        # never has been, so `payload.get("config", {})` always evaluated to
        # {}. That silently defeated KOPIA_PASSWORD, made retention settings
        # always fall back to their hardcoded defaults regardless of admin
        # config, and made sync_snapshots always take the pgbackrest branch.
        # The payload already *is* the config; use it directly.
        config = payload

        cmd = []
        if engine == "kopia":
            cmd = ["kopia", "snapshot", "create", "--json", "--", target_path]
        elif engine == "pgbackrest":
            # Anything but an explicit "incr" is a full backup. pgBackRest itself takes a full when an incremental has none
            # to build on.
            backup_type = "incr" if config.get("backup_type") == "incr" else "full"
            cmd = ["pgbackrest", "backup", f"--stanza={target_path}", f"--type={backup_type}"]
            repo_n = _pgbackrest_repo_number(config)
            if repo_n:
                # Repository defined in pgbackrest.conf on the host (its
                # storage settings and any cipher passphrase live there).
                cmd.append(f"--repo={repo_n}")
            elif config.get("storage_type") in ("s3", "b2"):
                cmd.extend(_pgbackrest_s3_repo_args(config, target_path))
            keep_daily = config.get("keep_daily", 0)
            if keep_daily > 0:
                cmd.append(f"--repo{repo_n or 1}-retention-full={keep_daily}")
                # keep_daily is then days: pgBackRest keeps the newest full older than that, and every backup after it.
                if config.get("retention_by_days"):
                    cmd.append(f"--repo{repo_n or 1}-retention-full-type=time")

        elif engine == "kopia_policy":
            keep_daily = config.get("keep_daily", 7)
            keep_weekly = config.get("keep_weekly", 4)
            keep_monthly = config.get("keep_monthly", 6)
            exclude_patterns = config.get("exclude_patterns", "")

            # Flags first: kopia treats everything after "--" as a target, so flags placed
            # after it made the command fail and no retention was ever applied.
            cmd = ["kopia", "policy", "set"]
            cmd.extend(
                [
                    f"--keep-latest={max(keep_daily, 1)}",  # never 0: the newest snapshot must survive
                    f"--keep-daily={keep_daily}",
                    f"--keep-weekly={keep_weekly}",
                    f"--keep-monthly={keep_monthly}",
                ]
            )
            if exclude_patterns:
                for line in exclude_patterns.splitlines():
                    if line.strip():
                        cmd.append(f"--add-ignore={line.strip()}")
            cmd.extend(["--", target_path])
        elif engine == "sync_snapshots":
            if config.get("config_engine") == "kopia":
                cmd = ["kopia", "snapshot", "list", "--json"]
            else:
                cmd = ["pgbackrest", "info", f"--stanza={target_path}", "--output=json"]
                repo_n = _pgbackrest_repo_number(config)
                if repo_n:
                    cmd.append(f"--repo={repo_n}")
                elif config.get("storage_type") in ("s3", "b2"):
                    cmd.extend(_pgbackrest_s3_repo_args(config, target_path))
        elif engine == "restore_drill":
            script_path = payload.get("script")
            allowed_base = os.environ.get("BACKUP_WORKER_SCRIPTS_DIR", "/opt/hams/daemons/backup_worker/scripts")
            try:
                abs_script_path = os.path.realpath(os.path.normpath(script_path)) if script_path else ""
            except OSError:
                abs_script_path = os.path.abspath(script_path) if script_path else ""
            if (
                script_path
                and ".." not in script_path.split(os.path.sep)
                and abs_script_path.startswith(allowed_base + "/")
                and os.path.exists(script_path)
                and os.access(script_path, os.X_OK)
                and script_path.endswith(".py")
            ):
                cmd = [script_path]
            else:
                error_msg = (
                    """Invalid or missing restore drill script: """
                    f"""{script_path}. Must be a .py script."""
                )
                raise ValueError(error_msg)
        elif engine == "restore_cmd":
            cmd = payload.get("cmd_args", [])
            # Security hardening: ensure cmd is a list and contains only allowed binaries
            allowed_binaries = ["kopia", "pgbackrest"]
            if (
                not cmd
                or not isinstance(cmd, list)
                or cmd[0] not in allowed_binaries
            ):
                raise PermissionError(f"Unauthorized command execution attempt: {cmd}")

            if cmd[0] == "kopia":
                # Ensure we don't accidentally write where we shouldn't
                # Kopia restore usually takes a target path as the last argument
                # Odoo-side validation already checks this, but we reinforce here.
                # Expected: ['kopia', 'restore', <snap_id>, <target_path>]
                if len(cmd) != 4 or cmd[1] != "restore":
                    raise ValueError(f"Invalid arguments for kopia restore: {cmd}")
                if cmd[2].startswith("-"):
                    raise PermissionError(f"Malicious snap_id detected: {cmd[2]}")
                target_path_arg = cmd[-1]
                # Re-validate the path in the worker context
                if (
                    target_path_arg.startswith("-")
                    or ".." in target_path_arg
                    or any(c in target_path_arg for c in "; &|`$()<>*?[]{\n'\"")
                ):
                    err_msg = f"""Malicious path detected in worker: {target_path_arg}"""
                    raise PermissionError(err_msg)
                
                try:
                    abs_path = os.path.realpath(os.path.normpath(target_path_arg))
                except OSError:
                    abs_path = os.path.abspath(target_path_arg)
                allowed_restore_base = "/var/lib/odoo/backups"
                if not (abs_path == allowed_restore_base or abs_path.startswith(allowed_restore_base + "/")):
                    err_msg = f"""Malicious path outside allowed base directory: {abs_path}"""
                    raise PermissionError(err_msg)
                _prune_old_restores()

            elif cmd[0] == "pgbackrest":
                # Expected: ['pgbackrest', 'restore', '--stanza=...', '--set=...']
                # Ensure no dangerous flags are injected
                if len(cmd) < 2 or cmd[1] != "restore":
                    raise ValueError(f"Invalid pgbackrest command: {cmd}")
                for arg in cmd[2:]:
                    if not arg.startswith("--") or "=" not in arg:
                        raise PermissionError(f"Invalid argument format in worker: {arg}")
                    key, val = arg.split("=", 1)
                    if key == "--stanza" and not re.match(r"^[a-zA-Z0-9_]+\Z", val):
                        raise PermissionError(f"Invalid stanza name in worker: {val}")
                    elif not re.match(r"^[a-zA-Z0-9_.:-]+\Z", val):
                        err_msg = f"""Malicious argument detected in worker: {arg}"""
                        raise PermissionError(err_msg)

        if not cmd:
            raise ValueError(f"No command generated for engine: {engine}")

        # Keyed off the actual command being run (cmd[0] == "kopia"), not the
        # outer routing "engine" value -- that's what let every restore of a
        # password-protected Kopia snapshot run with no password: restores
        # use engine == "restore_cmd", which never matched the old
        # `engine == "kopia"` check, even when cmd[0] genuinely was "kopia".
        # This also correctly covers kopia_policy and sync_snapshots kopia
        # invocations, which had the identical gap.
        env_vars = os.environ.copy()
        storage_type = config.get("storage_type") or "local"
        if cmd[0] == "kopia":
            if config.get("kopia_password"):
                env_vars["KOPIA_PASSWORD"] = config["kopia_password"]
            if storage_type in ("s3", "b2"):
                # AWS_ACCESS_KEY_ID / AWS_SECRET_ACCESS_KEY are kopia's own
                # documented env-var overrides for --access-key /
                # --secret-access-key (confirmed via `kopia repository
                # connect s3 --help` on this box) -- used instead of the
                # CLI flags so the credentials never land in the
                # `logger.info("Executing: %s", ...)` argv log line below.
                if config.get("access_key"):
                    env_vars["AWS_ACCESS_KEY_ID"] = config["access_key"]
                if config.get("secret_key"):
                    env_vars["AWS_SECRET_ACCESS_KEY"] = config["secret_key"]
                # KOPIA_CONFIG_PATH (kopia's own env-var form of
                # --config-file, confirmed via --help and by direct testing
                # against a real repository.config on this box) routes
                # every kopia invocation below -- snapshot create, policy
                # set, snapshot list, restore -- at this backup.config's own
                # per-config repository state, not kopia's single global
                # default config.
                config_file = _kopia_config_file(config_id)
                env_vars["KOPIA_CONFIG_PATH"] = config_file
                _ensure_kopia_s3_repository(config, env_vars, config_file)
        elif (
            cmd[0] == "pgbackrest"
            and storage_type in ("s3", "b2")
            and not _pgbackrest_repo_number(config)
        ):
            # See _pgbackrest_s3_repo_args' own docstring: pgbackrest's CLI
            # refuses these two options as command-line flags outright.
            if config.get("access_key"):
                env_vars["PGBACKREST_REPO1_S3_KEY"] = config["access_key"]
            if config.get("secret_key"):
                env_vars["PGBACKREST_REPO1_S3_KEY_SECRET"] = config["secret_key"]

        if _pgbackrest_requires_sidecar(cmd):
            # This daemon cannot run this operation itself -- see
            # _run_pgbackrest_via_sidecar()'s own docstring. Nothing is
            # streamed incrementally here (the sidecar captures all of its
            # own output before this call returns), so the whole result
            # lands in one append_log call below instead of the throttled
            # per-chunk updates the direct-subprocess path uses.
            command_summary = _describe_command(cmd)
            logger.info(
                "Delegating to privileged pgbackrest sidecar: %s",
                command_summary,
            )
            # Acknowledge BEFORE the long wait. RabbitMQ closes the channel of a consumer that holds
            # a delivery unacknowledged for longer than consumer_timeout (30 minutes by default),
            # and the broker then redelivers the message. A full backup of production takes 37 to
            # 53 minutes, so without this every backup would be redelivered and run again, forever
            # (a second and third full backup would start the moment the first one finished).
            # The job row in Odoo, not the broker, tracks this job from here, and the request file
            # in the spool directory is the durable hand-off to the sidecar.
            # Cancel the consumer first: with prefetch 1 the ack lets the broker deliver the next message (the
            # hourly sync_snapshots) into this connection, where pika holds it unacknowledged until this callback
            # returns, and 30 minutes later the broker closes the channel (406). 2026-11-29: that lost the result of
            # a backup that had finished, and the job was marked failed (ticket 116). main() consumes again after
            # this callback returns.
            ch.basic_cancel(method.consumer_tag)
            ack()
            return_code, sidecar_output = _run_pgbackrest_via_sidecar(cmd, config, job_id, channel=ch)
            # Don't send sidecar_output here: the
            # shared "Write final state and send any remaining buffer" block just
            # below unconditionally appends it to unsent_buffer and sends it again,
            # so an early send here would put every sidecar backup's full
            # output into the job log twice. The direct-Popen path's own loop
            # clears unsent_buffer = "" after each throttled send specifically to
            # avoid this; this branch has nothing to clear because it never sends
            # early in the first place.
            log_buffer = _append_capped("", sidecar_output)
            output_tail = sidecar_output[-500:]
            unsent_buffer = log_buffer
        else:
            if not shutil.which(cmd[0]):
                warn_msg = f"""Required binary {cmd[0]} not found. JIT Binary Self-Healing should fetch it here."""
                logger.warning(warn_msg)
                err_msg = f"""Binary {cmd[0]} not found in PATH."""
                raise OSError(err_msg)

            command_summary = _describe_command(cmd)
            logger.info("Executing: %s", command_summary)

            proc = subprocess.Popen(
                cmd,
                stdout=subprocess.PIPE,
                stderr=subprocess.STDOUT,
                text=True,
                env=env_vars,
                shell=False,
            )

            log_buffer = ""
            output_tail = ""
            unsent_buffer = ""
            last_update = time.time()

            for chunk in _read_stdout_chunks(proc, ch):
                log_buffer = _append_capped(log_buffer, chunk)
                unsent_buffer = _append_capped(unsent_buffer, chunk)
                output_tail = (output_tail + chunk)[-500:]
                # Throttle updates to Odoo to avoid overwhelming it
                if time.time() - last_update > 2.0 and unsent_buffer:
                    try:
                        _json2_call(
                            "backup.job",
                            "append_log",
                            svc_uid=svc_uid,
                            ids=[job_id],
                            text_chunk=unsent_buffer,
                        )
                        unsent_buffer = ""
                    except OdooAPIError as e:
                        # _json2_call raises OdooAPIError (OdooUnavailableError for a connection failure or 5xx),
                        # never URLError. The text stays in unsent_buffer and goes out with the final update; the
                        # running command must not be abandoned over a log line.
                        logger.warning("Throttled log update failed: %s", e)
                    last_update = time.time()

            proc.stdout.close()
            return_code = proc.wait()

        final_state = "done" if return_code == 0 else "failed"
        output_tail += f"\nProcess exited with code {return_code}"
        log_buffer += f"\nProcess exited with code {return_code}"
        unsent_buffer += f"\nProcess exited with code {return_code}"

        # Write final state and send any remaining buffer
        _narrow_call("backup.job", "report_state", {"state": final_state}, svc_uid, [job_id], state=final_state)
        result_reported = True
        if unsent_buffer:
            _json2_call(
                "backup.job",
                "append_log",
                svc_uid=svc_uid,
                ids=[job_id],
                text_chunk=unsent_buffer,
            )

        if final_state == "done":
            if engine in ("kopia", "pgbackrest", "restore_cmd"):
                _json2_call(
                    "backup.config",
                    "action_sync_snapshots",
                    svc_uid=svc_uid,
                    ids=[config_id],
                )
            elif engine == "sync_snapshots":
                try:
                    # Clean the buffer of the exit message before parsing JSON
                    parts = log_buffer.split("\nProcess exited")
                    json_str = parts[0].strip()

                    match = re.search(r'(\[.*\]|\{.*\})', json_str, re.DOTALL)
                    if match:
                        json_str = match.group(1)

                    data = json.loads(json_str)
                    _json2_call(
                        "backup.config",
                        "action_process_snapshot_data",
                        svc_uid=svc_uid,
                        ids=[config_id],
                        data=data,
                        engine=config.get("config_engine"),
                    )
                except (json.JSONDecodeError, KeyError, ValueError) as e:
                    sync_err_msg = """Failed to parse sync data for engine %s: %s"""
                    logger.error(sync_err_msg, engine, e)
                    _json2_call(
                        "backup.config",
                        "report_backup_failure",
                        svc_uid=svc_uid,
                        ids=[config_id],
                        message=f"Sync Parse Error: {e}",
                    )
            elif engine == "restore_drill":
                _narrow_call(
                    "backup.config",
                    "record_drill_time",
                    {"last_drill_time": time.strftime("%Y-%m-%d %H:%M:%S", time.gmtime())},
                    svc_uid,
                    [config_id],
                )

        else:
            error_msg = (
                f"{engine.capitalize()} failed for job {job_id}: {output_tail[-500:]}"
            )
            _json2_call(
                "backup.config",
                "report_backup_failure",
                svc_uid=svc_uid,
                ids=[config_id],
                message=error_msg,
            )

        ack()
        logger.info("Job %s finished: %s", job_id, final_state)

    except MemoryError:
        # Genuinely fatal: the process cannot be trusted to keep consuming.
        # Fail fast and let the supervisor restart it.
        raise
    except Exception as e:  # audit-ignore-catch-all: one job's unanticipated failure must fail that job only, not the consuming daemon; MemoryError is re-raised above  # fmt: skip
        if result_reported:
            # The job's result is recorded. A failure of the log send or the snapshot sync afterwards says nothing about
            # the backup, so it is not filed as a backup failure and the message is not run again.
            logger.warning("Job %s: error after its result was reported (ignored): %s: %s", job_id, type(e).__name__, e)
            ack()
            return
        # Any other exception, expected (OdooAPIError, OSError, ...) or not
        # (KeyError, AttributeError from a future edit), fails only THIS job.
        # It is logged with its traceback and job context, reported to Odoo
        # below, and the message is acked so the worker keeps consuming.
        logger.exception(
            "Error processing job %s: %s: %s",
            job_id if "job_id" in locals() else "unknown",
            type(e).__name__,
            e,
        )
        # If possible, report the failure back to Odoo before acking
        report_failed = False
        try:
            payload = json.loads(body)
            job_id = payload.get("job_id")
            config_id = payload.get("config_id")
            svc_uid = payload.get("svc_uid")
            if job_id:
                try:
                    _narrow_call("backup.job", "report_state", {"state": "failed"}, svc_uid, [job_id], state="failed")
                except OdooUnavailableError:
                    raise
                except OdooAPIError as refused:
                    # Odoo keeps a job it was told is done as done (report_state): the step after that failed. The log line and
                    # the configuration's failure report below still go out.
                    logger.warning("Job %s keeps its state: %s", job_id, refused)
                _json2_call(
                    "backup.job",
                    "append_log",
                    svc_uid=svc_uid,
                    ids=[job_id],
                    text_chunk=f"\nWorker Error: {e}",
                )
            if config_id:
                err_msg = f"""Worker Error ({type(e).__name__}): {e}"""
                _json2_call(
                    "backup.config",
                    "report_backup_failure",
                    svc_uid=svc_uid,
                    ids=[config_id],
                    message=err_msg,
                )
        except Exception as inner_e:  # audit-ignore-catch-all: failure-reporting must never kill the consuming daemon  # fmt: skip
            # Reporting must never kill the daemon either (e.g. a body that
            # is valid JSON but not an object raises AttributeError here).
            report_err_msg = """Failed to report failure back to Odoo: %s"""
            logger.exception(report_err_msg, inner_e)
            report_failed = isinstance(e, OdooUnavailableError) or isinstance(inner_e, OdooUnavailableError)
        if report_failed:
            # Odoo is unreachable or refuses our key, so neither the job nor its failure could be recorded.
            # Acking would lose the job without a trace (jobs 794-1019 and the daily full were lost this way
            # in the 2026-10-27 key rotation, ticket 116); the broker redelivers it instead.
            logger.error("Job could not be reported to Odoo; putting it back on the queue.")
            requeue()
        else:
            ack()


def main():
    _require_rabbitmq_credentials()
    while True:
        connection = None
        try:
            credentials = pika.PlainCredentials(RMQ_USER, RMQ_PASS)
            parameters = pika.ConnectionParameters(
                host=RABBITMQ_HOST, credentials=credentials
            )
            connection = pika.BlockingConnection(parameters)
            channel = connection.channel()

            channel.queue_declare(queue="backup_tasks", durable=True)
            channel.basic_qos(prefetch_count=1)
            channel.basic_consume(queue="backup_tasks", on_message_callback=execute_job)

            info_msg = """Connected to RABBITMQ. Waiting for backup tasks..."""
            logger.info(info_msg)
            channel.start_consuming()
            # Only a callback that cancelled its consumer (a long backup, see execute_job) ends start_consuming():
            # close this connection and consume again on a new one.
        except pika.exceptions.AMQPConnectionError:
            logger.warning("RabbitMQ offline. Retrying in 5s...")
            time.sleep(5)  # audit-ignore-sleep: [@ANCHOR: backup_management:COMM_audit_ignore_sleep_1]
        except pika.exceptions.AMQPError as e:
            proto_err_msg = """RabbitMQ protocol error: %s. Restarting..."""
            logger.error(proto_err_msg, e)
            time.sleep(5)  # audit-ignore-sleep: [@ANCHOR: backup_management:COMM_audit_ignore_sleep_3]
        except OdooAPIError as e:
            err_msg = """Fatal Odoo API error in main loop: %s. Retrying in 10s..."""
            logger.error(err_msg, e)
            time.sleep(10)  # audit-ignore-sleep: [@ANCHOR: backup_management:COMM_audit_ignore_sleep_2]
        except (
            ValueError,
            TypeError,
            OSError,
        ) as e:
            err_msg = """Unexpected error in main loop: %s. Restarting..."""
            logger.exception(err_msg, e)
            time.sleep(5)  # audit-ignore-sleep: [@ANCHOR: backup_management:COMM_audit_ignore_sleep_4]
        finally:
            # Every way out of the try (a cancelled consumer, an error before the retry) closes the socket; a retry used to leave
            # the old connection open each time.
            if connection is not None and connection.is_open:
                try:
                    connection.close()
                except pika.exceptions.AMQPError as close_error:
                    logger.warning("Closing the RabbitMQ connection failed (already broken): %s", close_error)


# [@ANCHOR: backup_management:worker_run]
def run():
    """main(), with an uncaught exception reported to the exception tickets and then raised again, so the
    process still dies and systemd (Restart=always, then OnFailure=) still sees it."""
    with reporting_failures("backup.worker.service"):
        main()


if __name__ == "__main__":
    if "--start-test" in sys.argv:
        try:
            _require_rabbitmq_credentials()
            credentials = pika.PlainCredentials(RMQ_USER, RMQ_PASS)
            parameters = pika.ConnectionParameters(
                host=RABBITMQ_HOST, credentials=credentials
            )
            conn = pika.BlockingConnection(parameters)
            conn.close()
            logger.info("Smoketest passed. Exiting successfully.")
            sys.exit(0)
        except (RuntimeError, pika.exceptions.AMQPError, OSError) as e:
            logger.error("Smoketest failed: %s", e)
            sys.exit(1)

    run()
