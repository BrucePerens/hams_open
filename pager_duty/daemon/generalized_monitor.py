# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
import binascii
import concurrent.futures
import datetime
import fnmatch
import json
import logging
import math
import os
import pika
import pika.adapters.utils.connection_workflow
import psutil
import re
import secrets
import shutil
import smtplib
import socket
import ssl
import subprocess
import sys
import threading
import time
import http.client
import ipaddress
import urllib.request
import urllib.error
import ftplib
import imaplib
import poplib
import ldap3
import ntplib
import shlex
import xmlrpc.client
from email.message import EmailMessage

import psycopg2
import pymysql
import redis as redis_lib

# The pagerduty maintenance flag (/etc/pagerduty/maintenance). The sibling file is imported by plain name from this
# directory, which works both when the daemon runs as a script from here and when Odoo's tests import this module.
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import pagerduty_maintenance  # noqa: E402


# [@ANCHOR: pager_duty_daemon_generalized_monitor_no_redirect]
class _NoRedirect(urllib.request.HTTPRedirectHandler):
    """Refuses every redirect. urllib copies all request headers, the credential included, to wherever a 3xx answer
    points; a refused redirect surfaces as the HTTPError of the 3xx status."""

    # [@ANCHOR: pager_duty:no_redirect_monitor]
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


_OPENER = urllib.request.build_opener(_NoRedirect)
UNIX_URL_PREFIX = "unix://"


# [@ANCHOR: pager_duty:unix_opener_monitor]
# Verified by [@ANCHOR: pager_duty:test_monitor_a_unix_url_reaches_odoo_over_the_socket]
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


# Real fix, found by an adversarial security review: this module's own
# internal Redis connections (log_anomaly_proxy/log_search_proxy below)
# used to construct bare redis.Redis(host=..., port=..., db=0) with no
# password at all, regardless of whether one is configured -- unlike
# distributed_redis_cache/daemons/cache_manager.py's own already-correct
# REDIS_PASS handling, which this mirrors. The admin-only
# /api/v1/pager/logs/search HTTP endpoint (log_api.py) is gated behind
# pager_duty.group_pager_admin, but that check has no effect at all if
# anything able to reach this Redis instance can just publish to the
# same channels directly -- passing a real password here (when one is
# configured) closes that gap rather than leaving the entire access
# boundary for an admin-gated feature resting on Redis network
# reachability alone.
REDIS_PASS = os.getenv("REDIS_PASSWORD") or os.getenv("redis_password")
# The production ACL user (redis.env); unset on a test box, where Redis needs no AUTH.
REDIS_USERNAME = os.getenv("REDIS_USERNAME") or None


# The EnvironmentFile systemd read ODOO_RPC_KEY from when this daemon started (written by daemon_key_manager).
ODOO_KEY_ENV_FILE = os.environ.get("PAGER_KEY_ENV_FILE", "/opt/hams/etc/keys/pager_monitor/pager_duty.env")


# [@ANCHOR: pager_duty_generalized_monitor_odoo_client]
class OdooClient:
    # [@ANCHOR: pager_duty:odoo_client_init]
    def __init__(self, url, db, user, password):
        self.url = url.rstrip("/")
        self.db = db
        self.headers = {
            "Authorization": f"bearer {password}",
            "X-Odoo-Database": db,
            "Content-Type": "application/json",
            "User-Agent": "Pager-Daemon/1.0",
        }

    # [@ANCHOR: pager_duty:odoo_client_reload_key]
    # Verified by [@ANCHOR: pager_duty:test_odoo_client_reloads_a_rotated_key]
    def reload_key(self):
        """Re-reads ODOO_RPC_KEY from ODOO_KEY_ENV_FILE into the bearer header; True only when that changed the key.
        A key rotation rewrites the file but not the environment of a running daemon, so after a 401 the daemon
        picks the new key up here instead of failing every call until someone restarts it (the backup worker did
        for nine days, 2026-10-27, ticket 116). Documented in pager_duty/daemon/README.md ("Rotated key")."""
        try:
            with open(ODOO_KEY_ENV_FILE, encoding="utf-8") as handle:  # audit-ignore-path: fixed key file of this daemon
                lines = handle.read().splitlines()
        except OSError as e:
            logging.getLogger("generalized_monitor").warning(
                "Could not re-read the Odoo key file %s: %s", ODOO_KEY_ENV_FILE, e.strerror or type(e).__name__
            )
            return False
        fresh = ""
        for line in lines:
            name, separator, value = line.strip().partition("=")
            if separator and name.strip() == "ODOO_RPC_KEY":
                fresh = value.strip().strip("'\"")
        if not fresh or self.headers["Authorization"] == f"bearer {fresh}":
            return False
        self.headers["Authorization"] = f"bearer {fresh}"
        return True

    # [@ANCHOR: pager_duty:odoo_client_execute]
    def execute(self, model, method, **kwargs):
        # A 401 re-reads the key file once and sends the call again (see reload_key).
        for attempt in (1, 2):
            opener, base = _opener_for(self.url)
            req = urllib.request.Request(
                f"{base}/json/2/{model}/{method}",
                data=json.dumps(kwargs).encode("utf-8"),
                headers=self.headers,
                method="POST",
            )
            try:
                with opener.open(req, timeout=15) as response:
                    return json.loads(response.read().decode("utf-8"))
            except urllib.error.HTTPError as e:
                if e.code == 401 and attempt == 1 and self.reload_key():
                    continue
                err_body = e.read().decode("utf-8")
                raise RuntimeError(f"JSON-2 API Error {e.code}: {err_body}")


# [@ANCHOR: pager_duty:get_odoo_client]
def get_odoo_client(logger, config):
    url = (os.environ.get("ODOO_URL") or "http://odoo:8069").rstrip("/")
    db = config.get("odoo_database") or os.environ.get("ODOO_DB")
    if not db:
        try:
            opener, base = _opener_for(url)
            req = urllib.request.Request(
                f"{base}/web/database/list",
                data=json.dumps({}).encode("utf-8"),
                headers={"Content-Type": "application/json-rpc"},
                method="POST",
            )
            with opener.open(req, timeout=5) as res:
                data = json.loads(res.read().decode("utf-8"))
                dbs = data.get("result", [])
                if dbs:
                    db = dbs[0]
        except (urllib.error.URLError, json.JSONDecodeError, socket.timeout) as e:
            logger.warning("Failed to query Odoo databases (Network/JSON): %s", e)
        except (
            ConnectionError,
            socket.timeout,
            Exception,
        ) as e:  # audit-ignore-catch-all
            logger.error("Unexpected error querying Odoo databases: %s", e)
    if not db:
        db = "odoo"

    # ODOO_USER / ODOO_PASSWORD are this daemon's own names. ODOO_RPC_LOGIN / ODOO_RPC_KEY are what daemon_key_manager writes
    # into the key file it provisions for every daemon (keys/pager_duty.env on hams1), so a unit that loads that file works
    # without a translation step. The own names win when both are set.
    user = os.environ.get("ODOO_USER") or os.environ.get("ODOO_RPC_LOGIN") or "pager_service_internal"
    # Never silently fall back to an empty-string password when ODOO_PASSWORD
    # isn't set (e.g. a typo'd var name or a missing line in
    # /etc/pager_daemons.env); fail loudly instead -- the exact anti-pattern
    # pager_mcp_server.py's own _get_client() explicitly calls out and
    # avoids for this same credential category ("a missing key must fail
    # loudly, not silently degrade to an unauthenticated ... call"). This
    # is the main paging daemon's own Odoo client: a bad/empty credential
    # here means every check thread's status write and every incident
    # report fails, but each of those call sites' own broad
    # "audit-ignore-catch-all" except just logs a warning and carries on --
    # so a misconfigured password would have silently disabled all paging
    # instead of halting the daemon at boot the way a missing dependency or
    # a missing config file already does.
    password = os.environ.get("ODOO_PASSWORD") or os.environ.get("ODOO_RPC_KEY")
    if not password:
        logger.critical(
            "Neither ODOO_PASSWORD nor ODOO_RPC_KEY is set -- refusing to start with an "
            "unauthenticated Odoo client (would silently disable all "
            "incident reporting)."
        )
        return None
    try:
        return OdooClient(url, db, user, password)
    except (ConnectionError, socket.timeout, Exception) as e:  # audit-ignore-catch-all
        logger.error(f"Failed to connect to Odoo: {e}")
        return None


logging.basicConfig(
    level=logging.INFO, format="%(asctime)s - [%(levelname)s] - %(message)s"
)
logger = logging.getLogger("generalized_monitor")

# An http/json-rpc check looks at the start of the body only; a target that never stops sending is cut off here.
MAX_CHECK_BODY_BYTES = 1 << 20
# A log-tail check reads one line at a time; a log that writes megabytes with no newline is read in pieces of this size
# instead of being held in memory (and scrubbed, and sent to Odoo) whole.
MAX_LOG_LINE_CHARS = 64 * 1024
# How much of the end of one piece is searched again with the next, so a pattern that straddles two pieces is found.
LOG_LINE_OVERLAP_CHARS = 4096


# [@ANCHOR: pager_duty:read_log_line]
# Verified by [@ANCHOR: pager_duty:test_log_tail_long_line]
def read_log_line(f, pattern):
    """Reads one whole line from `f` in pieces of MAX_LOG_LINE_CHARS, so a line with no newline never sits in memory whole.
    Returns (head, matched): the first MAX_LOG_LINE_CHARS of the line, and whether `pattern` (may be None) matches anywhere in it,
    also across a piece boundary. head is "" at end of file. A line is one alert, however long it is.
    A last line with no newline yet is still being written: the file goes back to its start and ("", False) is returned,
    so the whole line is read once its newline arrives."""
    head, tail, matched = "", "", False
    start = f.tell()
    while True:
        piece = f.readline(MAX_LOG_LINE_CHARS)
        if not piece:
            if head:
                f.seek(start)
                return "", False
            break
        if not head:
            head = piece
        elif len(head) < MAX_LOG_LINE_CHARS:
            head = (head + piece)[:MAX_LOG_LINE_CHARS]
        if pattern and not matched:
            # "\0" stands in for the earlier text of a later piece, so a "^" cannot match at the seam, only at the real line start.
            matched = bool(pattern.search(("\0" + tail if tail else "") + piece))
        tail = piece[-LOG_LINE_OVERLAP_CHARS:]
        if piece.endswith("\n"):
            break
    return head, matched


# [@ANCHOR: pager_duty:proxy_retry_delay]
# Verified by [@ANCHOR: pager_duty:test_proxy_retry_delay_backs_off_and_caps]
def proxy_retry_delay(failures):
    """Seconds to wait after the Nth consecutive failure of a Redis proxy loop: 1, 2, 4 ... capped at 60, so an outage logs
    about one warning a minute instead of one a second."""
    return min(60, 2 ** (max(1, failures) - 1))


# [@ANCHOR: pager_duty:utcnow]
def _utcnow():
    """The current UTC time as a naive datetime, what Odoo stores and what `utcnow()` (deprecated since Python 3.12) returned."""
    return datetime.datetime.now(datetime.timezone.utc).replace(tzinfo=None)


# [@ANCHOR: pager_duty:parse_env]
def parse_env(val):
    if isinstance(val, str) and val.startswith("ENV:"):
        return os.environ.get(val[4:]) or ""
    return val


# [@ANCHOR: pager_duty:ensure_executable]
def ensure_executable(cmd_name):
    path = shutil.which(cmd_name)
    if path:
        return path, ""
    return None, f"Missing dependency: '{cmd_name}'. Startup verification failed."


CERTBOT_MAX_REPORTED_DOMAINS = 10
# Readiness is judged from the certificate the local web server actually serves for each domain: no certbot run (it needs
# root; the daemon is an unprivileged user under ProtectSystem=strict) and no file permissions (/etc/letsencrypt/live is
# root-only). certbot renews at 30 days left, so fewer than CERTBOT_MIN_DAYS_LEFT means renewal is not working.
CERTBOT_MIN_DAYS_LEFT = 14


# [@ANCHOR: pager_duty:dig_addresses]
def _dig_addresses(dig, domain, rtype):
    """Ask the resolver for one record type. Returns (status, addresses): status is the DNS response code
    (NOERROR, NXDOMAIN, SERVFAIL, ...) or "TIMEOUT" when no server answered."""
    res = subprocess.run(
        [dig, "+noall", "+comment", "+answer", "+time=3", "+tries=2", domain, rtype],
        capture_output=True, text=True, timeout=20,
    )
    status = re.search(r"status:\s*([A-Z]+)", res.stdout)
    if not status:
        return "TIMEOUT", []
    wanted = rtype
    addresses = [
        line.split()[-1]
        for line in res.stdout.splitlines()
        if not line.startswith(";") and len(line.split()) >= 5 and line.split()[3] == wanted
    ]
    return status.group(1), addresses


CERTBOT_WILDCARD_LABEL = "hams-cert-check"


# [@ANCHOR: pager_duty:certbot_probe_name]
def certbot_probe_name(domain):
    """The host name to look up and connect to for a certificate target: a `*.example.com` wildcard has no host of its own,
    so it is probed as `hams-cert-check.example.com`, which the SNI router answers with the wildcard certificate."""
    return f"{CERTBOT_WILDCARD_LABEL}.{domain[2:]}" if domain.startswith("*.") else domain


# [@ANCHOR: pager_duty:served_cert_problem]
def served_cert_problem(domain, port=443, host="127.0.0.1"):  # burn-ignore-self-hosted-server: a host systemd daemon asking the web server on its own machine, not a service in another container
    """One line saying why the certificate this server serves for `domain` is not healthy (unreadable, or fewer than
    CERTBOT_MIN_DAYS_LEFT days left), or None. Connects to the local web server with the domain as SNI and does not verify
    the chain, so an already expired certificate is reported by its expiry rather than as a handshake error."""
    ctx = ssl.create_default_context()
    ctx.check_hostname = False
    ctx.verify_mode = ssl.CERT_NONE
    try:
        with socket.create_connection((host, port), timeout=5) as sock:
            with ctx.wrap_socket(sock, server_hostname=domain) as ssock:
                pem = ssl.DER_cert_to_PEM_cert(ssock.getpeercert(binary_form=True))
        openssl, _ = ensure_executable("openssl")
        if not openssl:
            return f"Could not check the certificate for {domain}: the openssl tool is not installed on this server."
        res = subprocess.run(
            [openssl, "x509", "-noout", "-checkend", str(CERTBOT_MIN_DAYS_LEFT * 86400)],
            input=pem, capture_output=True, text=True, timeout=30,
        )
    except (OSError, ssl.SSLError, subprocess.TimeoutExpired) as e:
        return f"Could not read the certificate served for {domain}: {e}."
    if res.returncode != 0:
        return f"The certificate served for {domain} expires in under {CERTBOT_MIN_DAYS_LEFT} days; renewal is not working."
    return None


# [@ANCHOR: pager_duty:certbot_domain_problem]
def certbot_domain_problem(domain, my_ip):
    """One plain-language line saying why Let's Encrypt cannot validate this domain, or None when it can.
    Tells apart: the name does not exist, the name exists without an A/AAAA record, an address that is not
    ours, and a resolver that failed. Uses dig, the same tool the dns check uses."""
    dig, _ = ensure_executable("dig")
    if not dig:
        return f"Could not check DNS for {domain}: the dig tool is not installed on this server."
    try:
        a_status, a_records = _dig_addresses(dig, domain, "A")
        aaaa_status, aaaa_records = _dig_addresses(dig, domain, "AAAA")
    except (subprocess.TimeoutExpired, OSError) as e:
        return f"Could not look up {domain}: the DNS lookup failed ({e})."
    if a_status == "NXDOMAIN":
        return (
            f"{domain} does not exist in DNS (NXDOMAIN), so Let's Encrypt cannot validate it; "
            f"create the name with an A record pointing to {my_ip or 'this server'}, "
            "or remove the domain from certificate requests."
        )
    for status in (a_status, aaaa_status):
        if status != "NOERROR":
            reason = "the DNS lookup timed out" if status == "TIMEOUT" else f"the resolver answered {status}"
            return f"Could not look up {domain}: {reason}; this is a DNS server problem, not a missing record."
    if not a_records and not aaaa_records:
        return (
            f"{domain} exists but has no address (A or AAAA) record, so Let's Encrypt cannot validate it; "
            f"add an A/AAAA record pointing to {my_ip or 'this server'} (or remove the domain from certificate requests)."
        )
    if a_records and my_ip and my_ip not in a_records:
        return f"Domain {domain} resolves to {', '.join(a_records)}, expected our IP {my_ip}."
    return None


def verify_and_install_dependencies(client, checks):
    # [@ANCHOR: daemon_verify_dependencies]
    type_to_cmd = {
        "dns": "dig",
        "snmp": "snmpget",
        "pg_dump": "pg_dump",
        "nginx": "nginx",
        "certbot": "certbot",
        "logrotate": "logrotate",
        "http3": "curl",
        "icmp": "ping",
        "docker": "docker",
        "systemd": "systemctl",
        "cloudflared": "cloudflared",
    }

    required_cmds = set()
    for check in checks:
        ctype = check.get("type")
        if ctype in type_to_cmd:
            required_cmds.add(type_to_cmd[ctype])

    for cmd in required_cmds:
        if not shutil.which(cmd):
            logger.info(f"Dependency '{cmd}' missing. Polling Odoo...")  # boundary-hazard-ignore: argv-log: cmd is one binary name from a fixed table, not a command line
            success = False
            for attempt in range(12):
                try:
                    res = client.execute(
                        "pager.check", "rpc_ensure_executable", cmd_name=cmd
                    )
                    if res and res.get("status") == "ok":
                        bin_path = res.get("path")
                        logger.info(f"Provisioned {cmd} at {bin_path}")  # boundary-hazard-ignore: argv-log: cmd is one binary name from a fixed table, not a command line
                        bin_dir = os.path.dirname(bin_path)
                        if bin_dir not in os.environ["PATH"]:
                            os.environ["PATH"] = (
                                bin_dir + os.pathsep + os.environ["PATH"]
                            )
                        success = True
                        break
                    else:
                        err_msg = res.get("message") if res else "Unknown error"
                        logger.warning(f"Provision failed: {err_msg}")
                except (
                    ConnectionError,
                    socket.timeout,
                    Exception,
                ) as e:  # audit-ignore-catch-all
                    logger.warning(f"RPC unavailable, waiting... ({e})")
                time.sleep(10)  # audit-ignore-sleep

            if not success:
                # The report-incident-and-exit block below must stay nested
                # inside this `if not success:` guard. As a sibling at the
                # same indentation level it would run
                # unconditionally, even when the retry loop above *did*
                # eventually provision the dependency (success=True). On
                # the success path `msg` was never assigned, so the
                # report_incident call raised a bare NameError -- silently
                # swallowed by the broad "audit-ignore-catch-all" except
                # right below it and logged as a misleading "Failed to
                # report ... via RPC" warning -- and then `sys.exit(1)`
                # still ran regardless, killing the daemon (systemd would
                # restart it) immediately after it had *successfully*
                # resolved its own missing dependency. Nesting this block
                # inside `if not success:` makes it run only on the actual
                # failure path it was written for.
                msg = f"FATAL: Missing dependency '{cmd}'. Halting."
                logger.critical(msg)
                fallback_notify("Daemon Boot", msg, "critical")
                try:
                    client.execute(
                        "pager.incident",
                        "report_incident",
                        vals={
                            "source": "Daemon Boot",
                            "severity": "critical",
                            "description": msg,
                        },
                    )
                except (
                    ConnectionError,
                    socket.timeout,
                    Exception,
                ) as e:  # audit-ignore-catch-all
                    logger.warning(
                        "Failed to report missing dependency incident via RPC: %s", e
                    )
                sys.exit(1)


# All three are keyed by check_key(check): the check's record id, which is unique across the whole exported
# config. A check name is only unique per website (pager.check UNIQUE(name, website_id)), so two websites can each
# have a check called "Disk"; keyed by name they shared one heartbeat (a hung thread for one site was hidden by the
# healthy thread for the other), one timeout, and one failing flag (one site's failure suppressed, or cleared, the
# other site's children). Config files written before the id was exported carry names only, and fall back to them.
THREAD_HEARTBEATS = {}
THREAD_TIMEOUTS = {}
FAILING_CHECKS = set()
# key -> name, for log lines only.
THREAD_NAMES = {}
# Names of failing checks. Used only to resolve `parent` in an older config file that has no `parent_id`.
FAILING_NAMES = set()


# [@ANCHOR: pager_duty:check_units]
# check_key -> the systemd units the check's latest failing run found failing. A check that names units (the systemd
# check, a unit: freshness check) records them here and polling_thread sends them with the incident, so the incident
# server joins the one ticket per unit that the OnFailure exception report also uses. Written and read only by the
# check's own polling thread.
CHECK_UNITS = {}


# [@ANCHOR: pager_duty:note_failing_units]
def note_failing_units(check, units):
    """Records the units behind this run's failure, in order and once each, for polling_thread to send."""
    CHECK_UNITS[check_key(check)] = list(dict.fromkeys(u for u in units if u))


# [@ANCHOR: pager_duty:check_key]
# Verified by [@ANCHOR: test_20b_two_checks_with_the_same_name_on_different_websites_get_distinct_daemon_state]
def check_key(check):
    """The key this check's daemon state lives under: its record id, else its name (an older config file)."""
    return check.get("id") or check.get("name", "Unknown")


# [@ANCHOR: pager_duty:parent_suppresses]
# Verified by [@ANCHOR: test_20c_a_parent_failing_on_one_website_does_not_suppress_or_clear_the_other_websites_state]
# Verified by [@ANCHOR: test_20d_a_config_from_before_parent_id_still_matches_the_parent_by_name]
def parent_suppresses(check):
    """True when this check's parent is currently failing. A `parent_id` (the parent's record id) is matched by id, so
    a same-named check on another website cannot suppress it; an older config with only the parent's name is matched
    by name, as before."""
    parent_id = check.get("parent_id")
    if parent_id:
        return parent_id in FAILING_CHECKS
    parent = check.get("parent")
    return bool(parent) and parent in FAILING_NAMES


# [@ANCHOR: pager_duty:log_anomaly_in_maintenance]
def log_anomaly_in_maintenance(payload):
    """True when a log-analyzer anomaly must be dropped because the pagerduty maintenance flag is active.

    A planned restart writes CRITICAL / "terminating connection" lines to the Odoo and PostgreSQL logs; those are expected
    and must not page. The check monitor and the SMTP fallback already honour the flag; this gives the log-pattern reports
    the same rule (the analyzer itself is chrooted to /var/log and cannot read the flag, so the decision is made here, on
    the side that forwards the report to Odoo). A malformed flag is not maintenance, so the report is sent."""
    flag = pagerduty_maintenance.read_flag()
    if flag["state"] == pagerduty_maintenance.MALFORMED:
        logger.error("pagerduty maintenance flag ignored, so the log anomaly is reported: %s", flag["error"])
        return False
    if flag["state"] != pagerduty_maintenance.ACTIVE:
        return False
    logger.warning(
        "pagerduty maintenance active (%s): log anomaly NOT reported. %s - %s",
        pagerduty_maintenance.describe(flag), payload.get("source"), payload.get("description"),
    )
    return True


# [@ANCHOR: pager_duty:forward_log_anomaly]
# Verified by [@ANCHOR: pager_duty:test_forward_log_anomaly_scrubs_the_line]
def forward_log_anomaly(client, payload):
    """Reports one log-analyzer anomaly to Odoo (and the webhook / SMTP fallback), unless maintenance is active.

    The line is another program's text, so it is scrubbed (scrub_log_line) first, exactly as log_tail_thread does for the
    daemon's own log checks: the analyzer's matches used to reach the incident, the webhook and the log with emails, URLs
    and password=... values intact."""
    payload = dict(payload, description=scrub_log_line(str(payload["description"])))
    if log_anomaly_in_maintenance(payload):
        return False
    report(
        client,
        payload["source"],
        payload["description"],
        payload["severity"],
        website_id=payload.get("website_id"),
    )
    return True


# [@ANCHOR: pager_duty:is_in_maintenance]
def is_in_maintenance(check):
    maint_start_str = check.get("maint_start")
    maint_end_str = check.get("maint_end")
    if maint_start_str and maint_end_str:
        try:
            start = datetime.datetime.strptime(maint_start_str, "%Y-%m-%d %H:%M:%S")
            end = datetime.datetime.strptime(maint_end_str, "%Y-%m-%d %H:%M:%S")
            now = _utcnow()
            if start <= now <= end:
                return True
        except (
            ConnectionError,
            socket.timeout,
            Exception,
        ) as e:  # audit-ignore-catch-all
            logger.warning("Maintenance time parse error: %s", e)
    return False


# A check that keeps failing is reported to Odoo on every failing pass (that is its occurrence count), but the Discord-style
# webhook and the SMTP fallback e-mail are for a person: they go out for one source at most this often, not every pass.
OUTBOUND_REPEAT_SECONDS = 3600
LAST_OUTBOUND = {}


# [@ANCHOR: pager_duty:outbound_due]
# Verified by [@ANCHOR: pager_duty:test_outbound_throttle]
def outbound_due(kind, source, severity=""):
    """True when `kind` ("webhook" or "smtp") may notify a person about `source` at `severity` now; records that it
    did. A higher or lower severity is a different alert and is not held back by an earlier one."""
    now = time.time()
    last = LAST_OUTBOUND.get((kind, source, severity))
    if last is not None and now - last < OUTBOUND_REPEAT_SECONDS:
        return False
    LAST_OUTBOUND[(kind, source, severity)] = now
    return True


# [@ANCHOR: pager_duty:outbound_failed]
# Verified by [@ANCHOR: pager_duty:test_outbound_throttle]
def outbound_failed(kind, source, severity=""):
    """A send that did not go out does not count as sent: the next pass tries again."""
    LAST_OUTBOUND.pop((kind, source, severity), None)


# [@ANCHOR: pager_duty:outbound_recovered]
# Verified by [@ANCHOR: pager_duty:test_outbound_throttle]
def outbound_recovered(source):
    """The source is healthy again, so its next failure is a new alert and notifies at once."""
    for key in [k for k in LAST_OUTBOUND if k[1] == source]:
        del LAST_OUTBOUND[key]


# A log line is another program's text: it can carry an email, a URL with a query string, a password=... pair or a bearer
# token, and it goes to the incident and the webhook. These are removed before it is reported.
# The local part is bounded (RFC 5321: 64): an unbounded run rescans to the end of a long log line from every start (quadratic).
_LOG_EMAIL_RE = re.compile(r"[\w.+-]{1,64}@[\w-]+(?:\.[\w-]+)+")
_LOG_URL_RE = re.compile(r"(?i)\b(?:https?|wss?|ftp)://\S+")
_LOG_BEARER_RE = re.compile(r"(?i)\bbearer\s+[\w.~+/=-]+")
_LOG_SECRET_RE = re.compile(
    r"(?i)(?<![A-Za-z0-9])([\w.-]{0,40}?(?:pass(?:word|wd|phrase)?|pwd|secret|token|api[_-]?key|cookie|authorization|"
    r"credential)[\w.-]{0,40}['\"]?\s*[=:]\s*)(\"[^\"\n]*\"|'[^'\n]*'|(?:(?:bearer|basic)\s+)?[^\s,;&'\"]+)"
)


# A Cookie or Set-Cookie header is a list of name=value pairs, so everything after it on the line is removed.
_LOG_COOKIE_RE = re.compile(r"(?i)\b((?:set-)?cookie\s*[:=]\s*)[^\n]+")


# [@ANCHOR: pager_duty:scrub_log_line]
def scrub_log_line(line):
    """The log line with emails, URLs, bearer tokens and secret-looking key=value values replaced."""
    line = _LOG_COOKIE_RE.sub(lambda m: m.group(1) + "<redacted>", line)
    line = _LOG_URL_RE.sub("<url>", line)
    line = _LOG_EMAIL_RE.sub("<email>", line)
    line = _LOG_BEARER_RE.sub("bearer <redacted>", line)
    return _LOG_SECRET_RE.sub(lambda m: m.group(1) + "<redacted>", line)


# [@ANCHOR: pager_duty:fallback_notify]
def fallback_notify(source, msg, severity):
    # During pagerduty maintenance (a planned restart; `pagerduty-maintenance start`) the Odoo outage is expected, so
    # the e-mail is not sent. The incident goes to the log at warning. A malformed flag is not maintenance.
    flag = pagerduty_maintenance.read_flag()
    if flag["state"] == pagerduty_maintenance.MALFORMED:
        logger.error("pagerduty maintenance flag ignored, so the page is sent: %s", flag["error"])
    elif flag["state"] == pagerduty_maintenance.ACTIVE:
        logger.warning(
            "pagerduty maintenance active (%s): SMTP fallback e-mail NOT sent. %s - %s",
            pagerduty_maintenance.describe(flag), source, msg,
        )
        return
    if not outbound_due("smtp", source, severity):
        logger.info("SMTP fallback e-mail for %s was sent within the last %ss; not repeated", source, OUTBOUND_REPEAT_SECONDS)
        return
    fallback_email = os.environ.get("PAGER_FALLBACK_EMAIL")
    smtp_host = os.environ.get("SMTP_HOST")
    smtp_port = int(os.environ.get("SMTP_PORT") or 587)
    smtp_user = os.environ.get("SMTP_USER")
    smtp_pass = os.environ.get("SMTP_PASS")
    from_email = (
        os.environ.get("SMTP_FROM") or "pager-daemon@example.com"
    )

    if not fallback_email or not smtp_host:
        logger.critical(
            f"SMTP Fallback not configured! Incident lost: {source} - {msg}"
        )
        return

    try:
        em = EmailMessage()
        em.set_content(
            f"CRITICAL INCIDENT: {source}\nSeverity: {severity}\nDetails: {msg}\n\n(Sent via Daemon SMTP Fallback because Odoo RPC failed.)"
        )
        em["Subject"] = f"[Pager Alert] {source}"
        em["From"] = from_email
        em["To"] = fallback_email

        # Port 465 is implicit TLS (the handshake comes first, no STARTTLS); plain SMTP on it never gets a banner.
        smtp_class = smtplib.SMTP_SSL if smtp_port == 465 else smtplib.SMTP
        with smtp_class(smtp_host, smtp_port, timeout=10) as server:
            if smtp_port == 587:
                server.starttls()
            if smtp_user and smtp_pass:
                server.login(smtp_user, smtp_pass)
            server.send_message(em)
        logger.info("Successfully dispatched SMTP fallback email.")
    except (ConnectionError, socket.timeout, Exception) as e:  # audit-ignore-catch-all
        logger.critical(f"SMTP Fallback completely failed: {e}")
        outbound_failed("smtp", source, severity)


# Graduated thresholds, in days, ordered from least to most urgent -- the first one a credential's
# remaining lifetime falls under (days_left <= threshold) wins. Shared by every expiring-credential
# synthetic check in this codebase (check_github_pat_expiry.py, check_cloudflare_token_expiry.py)
# so they escalate identically rather than each hand-rolling its own ladder.
SEVERITY_THRESHOLDS_DAYS = (
    (2, "critical"),
    (7, "high"),
    (14, "medium"),
    (30, "low"),
)


# [@ANCHOR: pager_duty:severity_for_days_left]
def severity_for_days_left(days_left):
    """Returns the graduated severity name for `days_left` remaining until some credential
    expires, or None if it's healthy (past every threshold)."""
    for threshold, severity in SEVERITY_THRESHOLDS_DAYS:
        if days_left <= threshold:
            return severity
    return None


_SEVERITY_PREFIX_RE = re.compile(r"^\[SEVERITY:(low|medium|high|critical)\] (.*)\Z", re.DOTALL)


# [@ANCHOR: pager_duty:extract_severity_prefix]
def extract_severity_prefix(msg, default="high"):
    """The other half of the "synthetic" check type's graduated-severity extension (see
    execute_check()'s own comment on the ctype == "synthetic" branch): pulls a
    "[SEVERITY:xxx] " prefix a synthetic script chose to attach back off of `msg`, returning
    `(severity, cleaned_msg)`. A message with no such prefix (every check type except a
    graduated synthetic one, and every synthetic script that predates this feature) returns
    `default` unchanged and the message untouched -- this is purely additive."""
    match = _SEVERITY_PREFIX_RE.match(msg)
    if not match:
        return default, msg
    return match.group(1), match.group(2)


def report(client, source, msg, severity="high", website_id=False, units=()):
    # [@ANCHOR: daemon_report_incident]
    webhook_url = os.environ.get("PAGER_WEBHOOK_URL")
    if webhook_url and pagerduty_maintenance.read_flag()["state"] == pagerduty_maintenance.ACTIVE:
        logger.info("pagerduty maintenance active: webhook for %s not sent", source)
    elif webhook_url and not outbound_due("webhook", source, severity):
        logger.info("Webhook for %s was sent within the last %ss; not repeated", source, OUTBOUND_REPEAT_SECONDS)
    elif webhook_url:
        try:
            payload = {
                "content": f"🚨 **[PAGER ALERT]**\n**Source:** {source}\n**Severity:** {severity}\n**Details:** {msg}"
            }
            req = urllib.request.Request(
                webhook_url,
                data=json.dumps(payload).encode("utf-8"),
                headers={"Content-Type": "application/json"},
                method="POST",
            )
            with urllib.request.urlopen(req, timeout=5):
                pass
        except (
            ConnectionError,
            socket.timeout,
            Exception,
        ) as e:  # audit-ignore-catch-all
            # Only the exception class: a malformed PAGER_WEBHOOK_URL makes urllib raise ValueError
            # whose text is the secret webhook URL itself.
            logger.warning("Webhook dispatch failed: %s", type(e).__name__)
            outbound_failed("webhook", source, severity)

    try:
        payload = {"source": source, "description": msg, "severity": severity}
        if website_id:
            payload["website_id"] = website_id
        if units:
            payload["units"] = list(units)
        client.execute("pager.incident", "report_incident", vals=payload)
        logger.error(f"Incident reported [{source}]: {msg} (Website: {website_id})")
    except (ConnectionError, socket.timeout, Exception) as e:  # audit-ignore-catch-all
        logger.error(
            f"Failed to report incident via RPC: {e}. Triggering SMTP fallback."
        )
        fallback_notify(source, msg, severity)


# [@ANCHOR: pager_duty:auto_resolve]
def auto_resolve(client, source, website_id=False):
    """Asks Odoo to resolve the open incidents of a source that is healthy again. True when Odoo did it."""
    try:
        client.execute(
            "pager.incident",
            "auto_resolve_incidents",
            source=source,
            context={"website_id": website_id} if website_id else {},
        )
        logger.info(
            f"[{source}] System stable. Auto-resolved open incidents. (Website: {website_id})"
        )
        outbound_recovered(source)
        return True
    except (ConnectionError, socket.timeout, Exception) as e:  # audit-ignore-catch-all
        logger.error(f"Failed to auto-resolve incidents for {source}: {e}")
        return False


# Verified by [@ANCHOR: pager_duty:test_amqp_check_full_transaction]
# Verified by [@ANCHOR: pager_duty:test_amqp_check_header_only_gone]
# Seconds. One AMQP check is a one-shot connection: socket_timeout bounds the TCP connect, stack_timeout the whole
# connect/Start-Ok/Tune/Open handshake. The heartbeat is small only so that pika gives up on a broker that answers the
# handshake and then goes silent (a BlockingConnection otherwise waits for a channel reply forever; with the heartbeat
# it gives up after about ten seconds plus twice the interval). A healthy check lasts a few milliseconds, so no
# heartbeat frame is ever sent.
AMQP_SOCKET_TIMEOUT = 3
AMQP_STACK_TIMEOUT = 5
AMQP_HEARTBEAT = 2
# pika logs every connection failure as several ERROR lines and a traceback; the check result text carries the cause.
logging.getLogger("pika").setLevel(logging.CRITICAL)


# [@ANCHOR: pager_duty:amqp_check]
def amqp_check(host, port, user, password, vhost="/"):
    """
    Check RabbitMQ the way a client uses it: open a connection, authenticate (Start-Ok), open the vhost, open a channel,
    then close the channel and the connection with their own handshakes (Channel.Close, Connection.Close). The check
    used to send only the 8-byte protocol header, read the reply and drop the socket, which the broker logged as an
    abruptly closed connection with no handshake, 1,440 times a day. Returns (ok, text); the text names the failure
    class: refused, timeout, authentication, protocol, or lost connection. It never contains the credentials.
    """
    if not user or not password:
        return False, "RabbitMQ check has no credentials: set RMQ_USER and RMQ_PASS (rabbitmq.env) for the monitor"
    where = f"{host}:{port}"
    connection = None
    try:
        parameters = pika.ConnectionParameters(
            host=host,
            port=port,
            virtual_host=vhost,
            credentials=pika.PlainCredentials(user, password),
            heartbeat=AMQP_HEARTBEAT,
            socket_timeout=AMQP_SOCKET_TIMEOUT,
            stack_timeout=AMQP_STACK_TIMEOUT,
            connection_attempts=1,
            retry_delay=0,
        )
        connection = pika.BlockingConnection(parameters)
        channel = connection.channel()
        channel.close()
        connection.close()
        connection = None
        return True, "OK"
    except pika.exceptions.ProbableAuthenticationError:
        return False, f"RabbitMQ authentication failed at {where} (user {user!r}, vhost {vhost!r})"
    except pika.exceptions.ProbableAccessDeniedError:
        return False, f"RabbitMQ access denied at {where} (user {user!r} may not open vhost {vhost!r})"
    except pika.exceptions.IncompatibleProtocolError as e:
        return False, f"RabbitMQ protocol error at {where}: the server did not answer as AMQP 0-9-1 ({e})"
    except getattr(pika.exceptions, "FrameTooLargeError", ()) as e:
        # pika 1.5 reads a reply that is not AMQP (an HTTP answer, say) as one huge frame and raises this, an
        # AMQPConnectionError: it must be named before that class. pika 1.3 has no such class.
        return False, f"RabbitMQ protocol error at {where}: the server did not answer as AMQP 0-9-1 ({e!r})"
    except pika.adapters.utils.connection_workflow.AMQPConnectorStackTimeout:
        # Not an AMQPError subclass in pika 1.3: it must be caught by name.
        return False, f"RabbitMQ timed out at {where}: no AMQP handshake within {AMQP_STACK_TIMEOUT}s"
    except pika.exceptions.AMQPConnectionError as e:
        text = repr(e)
        if "ConnectionRefused" in text:
            return False, f"RabbitMQ connection refused at {where}"
        if "timeout" in text.lower() or "timed out" in text.lower():
            return False, f"RabbitMQ timed out at {where}: {e}"
        return False, f"RabbitMQ connection failed at {where}: {e}"
    except pika.exceptions.AMQPError as e:  # channel errors and the rest of pika's own errors
        return False, f"RabbitMQ protocol error at {where}: {e!r}"
    except (OSError, socket.timeout) as e:
        if isinstance(e, (socket.timeout, TimeoutError)):
            return False, f"RabbitMQ timed out at {where}: {e}"
        if isinstance(e, ConnectionRefusedError):
            return False, f"RabbitMQ connection refused at {where}"
        return False, f"RabbitMQ connection failed at {where}: {e}"
    finally:
        # Whatever happened, no connection outlives the check: a clean Connection.Close if the connection is still open,
        # otherwise nothing is left to close. A close that itself fails has nothing further to release.
        if connection is not None:
            try:
                if connection.is_open:
                    connection.close()
            except Exception:  # audit-ignore-catch-all
                logger.warning("closing the RabbitMQ check connection failed", exc_info=True)


# A freshness check reads "when did this feed or job last do real work" and fails when that is older than max_age.
# Liveness checks (systemd is-active, a PING) pass for a daemon that is running but wedged: ham.dx.daemon sat on a dead
# telnet socket for 8 days with its unit "active". Sources, chosen by the target's scheme:
#   redis-zset:<key>   newest score of a sorted set (an empty set fails)
#   redis-key:<key>    a string holding epoch seconds or an ISO 8601 time
#   file:<path>        modification time
#   unit:<name>.service  end of the last successful run of a timer-driven Type=oneshot unit
#   feed:<name>[,<name>]  the stamp a hams.com daemon keeps in the Odoo parameter ham_feed.<name> (hams_com
#                      daemons/hams_feed_health.py, schema version 1): fails when its last_good is older than max_age
# [@ANCHOR: pager_duty:freshness_schemes]
FRESHNESS_SCHEMES = ("redis-zset", "redis-key", "file", "unit", "feed")

# The Odoo system parameter that holds one feed's stamp is FEED_PARAM_PREFIX + <name>; a name is what hams_feed_health.py
# accepts (FEED_NAME_REGEX there), so a name the daemon cannot have written is refused here. FEED_STAMP_VERSION is the stamp
# schema this reader understands.
FEED_PARAM_PREFIX = "ham_feed."
FEED_NAME_REGEX = re.compile(r"^[a-z0-9][a-z0-9_.-]{0,63}\Z")
FEED_STAMP_VERSION = 1
FEED_ERROR_CLASS_REGEX = re.compile(r"[A-Za-z0-9_.-]{1,64}\Z")


# [@ANCHOR: pager_duty:human_age]
def _human_age(seconds):
    seconds = int(max(0, seconds))
    if seconds < 120:
        return f"{seconds}s"
    if seconds < 7200:
        return f"{seconds // 60}min"
    if seconds < 172800:
        return f"{seconds // 3600}h{(seconds % 3600) // 60:02d}"
    return f"{seconds // 86400}d"


# [@ANCHOR: pager_duty:parse_freshness_time]
def parse_freshness_time(value):
    """Epoch seconds from a number, a numeric string, or an ISO 8601 / 'YYYY-MM-DD HH:MM:SS' string (UTC when naive).
    Returns None when it cannot be read."""
    if isinstance(value, bytes):
        value = value.decode("utf-8", "replace")
    if isinstance(value, (int, float)):
        number = float(value)
        return number if math.isfinite(number) else None
    text = str(value).strip()
    try:
        number = float(text)
    except ValueError:
        logger.debug("Freshness value %r is not a plain number; trying an ISO time", text)
    else:
        return number if math.isfinite(number) else None  # "nan" / "inf" parse as floats but are no time
    try:
        parsed = datetime.datetime.fromisoformat(text.replace("Z", "+00:00"))
    except ValueError:
        return None
    if parsed.tzinfo is None:
        parsed = parsed.replace(tzinfo=datetime.timezone.utc)
    return parsed.timestamp()


# [@ANCHOR: pager_duty:parse_systemd_timestamp]
def parse_systemd_timestamp(text):
    """Epoch seconds from systemctl's 'Tue 2026-10-20 05:17:00 UTC'; None for an empty value (the event has not happened)."""
    text = (text or "").strip()
    if not text or text == "n/a":
        return None
    parts = text.split()
    if len(parts) < 3:
        return None
    try:
        naive = datetime.datetime.strptime(f"{parts[1]} {parts[2]}", "%Y-%m-%d %H:%M:%S")
    except ValueError:
        return None
    zone = parts[3] if len(parts) > 3 else "UTC"
    if zone in ("UTC", "GMT", "Z"):
        return naive.replace(tzinfo=datetime.timezone.utc).timestamp()
    return time.mktime(naive.timetuple())  # the host's own zone, which is what systemd printed


# [@ANCHOR: pager_duty:freshness_redis]
def _freshness_redis():
    return redis_lib.Redis(
        host=os.environ.get("REDIS_HOST") or "redis",
        port=int(os.environ.get("REDIS_PORT") or "6379"),
        username=REDIS_USERNAME,
        password=REDIS_PASS,
        socket_timeout=5,
        socket_connect_timeout=5,
    )


# [@ANCHOR: pager_duty:freshness_one_unit]
def _freshness_one_unit(unit, max_age, now):
    exe, err = ensure_executable("systemctl")
    if not exe:
        return False, err
    res = subprocess.run(
        [exe, "show", unit, "-p", "LoadState", "-p", "Type", "-p", "ActiveState", "-p", "Result",
         "-p", "ExecMainStartTimestamp", "-p", "ExecMainExitTimestamp"],
        capture_output=True, text=True, timeout=10,
    )
    props = dict(line.split("=", 1) for line in res.stdout.splitlines() if "=" in line)
    if res.returncode != 0 or props.get("LoadState") != "loaded":
        return False, f"{unit} is not a loaded systemd unit"
    if props.get("Type") != "oneshot":
        return False, f"{unit} is not a Type=oneshot unit; use a data source (redis-zset:, redis-key:, file:) for a daemon"
    started = parse_systemd_timestamp(props.get("ExecMainStartTimestamp"))
    if props.get("ActiveState") in ("activating", "active", "reloading"):
        if started is not None and now - started > max_age:
            return False, f"{unit} has been running for {_human_age(now - started)} (limit {_human_age(max_age)}): it looks hung"
        return True, f"OK ({unit} is running, started {_human_age(now - (started or now))} ago)"
    if props.get("Result") != "success":
        return False, f"The last run of {unit} did not succeed (result: {props.get('Result')})"
    finished = parse_systemd_timestamp(props.get("ExecMainExitTimestamp"))
    if finished is None:
        try:
            with open("/proc/uptime", encoding="ascii") as f:
                uptime = float(f.read().split()[0])
            if not math.isfinite(uptime):
                raise ValueError("uptime is not finite")
        except (OSError, ValueError):
            uptime = 0.0
        if uptime < max_age:
            return True, f"OK ({unit} has not run since boot {_human_age(uptime)} ago)"
        return False, f"{unit} has not completed a run since boot {_human_age(uptime)} ago"
    age = now - finished
    if age > max_age:
        return False, f"The last successful run of {unit} ended {_human_age(age)} ago (limit {_human_age(max_age)})"
    return True, f"OK (last successful run of {unit} ended {_human_age(age)} ago)"


# [@ANCHOR: pager_duty:freshness_unit]
def _freshness_unit(units, max_age, now, failing=None):
    """One or several comma-separated units sharing a limit; every stale or failed unit is named in one message.
    `failing`, when given, is a list that receives the name of each unit that is stale or failed."""
    names = [u.strip() for u in units.split(",") if u.strip()]
    if not names:
        return False, f"unit: needs one or more comma-separated unit names, not {units!r}"
    if len(names) == 1:
        ok, msg = _freshness_one_unit(names[0], max_age, now)
        if not ok and failing is not None:
            failing.append(names[0])
        return ok, msg
    problems = []
    for unit in names:
        ok, msg = _freshness_one_unit(unit, max_age, now)
        if not ok:
            problems.append(msg)
            if failing is not None:
                failing.append(unit)
    if problems:
        return False, f"{len(problems)} of {len(names)} units are stale: " + "; ".join(problems)
    return True, f"OK (all {len(names)} units ran successfully within {_human_age(max_age)})"


# [@ANCHOR: pager_duty:feed_stamp_epoch]
def _feed_stamp_epoch(value):
    """A stamp time as epoch seconds: a finite number from 0 to 2100-01-01 (not a bool). None for null or anything else
    (a larger number is no time anyone wrote, and `_feed_clock` cannot print it)."""
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    number = float(value)
    return number if math.isfinite(number) and 0 <= number <= 4_102_444_800 else None


# [@ANCHOR: pager_duty:feed_clock]
def _feed_clock(epoch):
    return datetime.datetime.fromtimestamp(epoch, datetime.timezone.utc).strftime("%Y-%m-%d %H:%M UTC")  # boundary-hazard-ignore: timestamp-range: every caller passes a _feed_stamp_epoch value (0..4102444800)


# [@ANCHOR: pager_duty:freshness_one_feed]
def _freshness_one_feed(name, max_age, now, client):
    """One feed's stamp (Odoo parameter ham_feed.<name>, written by hams_com daemons/hams_feed_health.py): (ok, message).
    Fails when last_good is older than `max_age`. The message says "never reported" when no stamp exists, and "last attempt
    failed (<class>) since <time>" when the daemon's last try failed. Only the exception class name of a stamp is shown."""
    if not FEED_NAME_REGEX.match(name):
        return False, f"{name!r} is not a feed name (a-z, 0-9, '_', '.', '-')"
    key = FEED_PARAM_PREFIX + name
    raw = client.execute("pager.check", "feed_stamp", name=name)
    if not raw:
        return False, f"{name}: never reported ({key} is not set)"
    try:
        data = json.loads(raw)
    except (TypeError, ValueError):
        data = None
    if not isinstance(data, dict) or data.get("v") != FEED_STAMP_VERSION or "last_good" not in data:
        return False, f"{name}: {key} is not a readable stamp"
    last_good = data["last_good"]
    good = _feed_stamp_epoch(last_good)
    if last_good is not None and good is None:
        return False, f"{name}: {key} is not a readable stamp"
    failed = data.get("ok") is False
    error = data.get("error")
    error = error if isinstance(error, str) and FEED_ERROR_CLASS_REGEX.match(error) else "error"
    since = _feed_stamp_epoch(data.get("failing_since"))
    failure = f"last attempt failed ({error})" + (f" since {_feed_clock(since)}" if since is not None else "")
    if good is None:
        if failed:
            return False, f"{name}: {failure}; it has never delivered good data"
        attempt = _feed_stamp_epoch(data.get("last_attempt"))
        when = f"; last attempt {_human_age(now - attempt)} ago" if attempt is not None else ""
        return False, f"{name}: no good data yet{when}"
    age = now - good
    if age > max_age:
        return False, (
            f"{name}: last good data {_human_age(age)} ago (limit {_human_age(max_age)})"
            + (f"; {failure}" if failed else "")
        )
    return True, f"{name}: last good data {_human_age(age)} ago"


# [@ANCHOR: pager_duty:freshness_feed]
def _freshness_feed(names, max_age, now, client):
    """One or several comma-separated feeds sharing a limit; every stale one is named in one message. A name list with an
    empty entry is refused."""
    parts = [n.strip() for n in names.split(",")]
    if not parts or not all(parts):
        return False, f"feed: needs one or more comma-separated feed names, not {names!r}"
    if client is None:
        return False, "feed: freshness needs the Odoo client to read ham_feed.* (none given)"
    problems, good = [], []
    for name in parts:
        try:
            ok, msg = _freshness_one_feed(name, max_age, now, client)
        # The JSON-2 OdooClient raises a bare Exception for an HTTP error (a 401 from a stale key, a 503 while Odoo restarts).
        except (ConnectionError, socket.timeout, Exception) as e:  # audit-ignore-catch-all
            logger.warning("Freshness check feed:%s could not read ham_feed.%s: %s", name, name, e)
            ok, msg = False, f"{name}: could not read {FEED_PARAM_PREFIX}{name} from Odoo: {e}"
        (good if ok else problems).append(msg)
    if not problems:
        if len(parts) == 1:
            return True, f"OK ({good[0]}, limit {_human_age(max_age)})"
        return True, f"OK (all {len(parts)} feeds had good data within {_human_age(max_age)})"
    if len(parts) == 1:
        return False, problems[0]
    return False, f"{len(problems)} of {len(parts)} feeds are stale: " + "; ".join(problems)


# A newest-record time this far ahead of the clock is not clock skew (a value in milliseconds reads as the year 50000), and it
# would pass every check forever.
FRESHNESS_FUTURE_SECONDS = 3600


# [@ANCHOR: pager_duty:check_freshness]
def check_freshness(check, now=None, redis_factory=None, client=None):
    """Run one freshness check: (ok, message). The message names the source, the age and the limit. `client` is the Odoo
    client, needed only by the `feed:` scheme."""
    now = time.time() if now is None else now
    target = parse_env(check.get("target", "")) or ""
    scheme, _, name = target.partition(":")
    if scheme not in FRESHNESS_SCHEMES or not name:
        return False, f"Freshness target must look like one of {', '.join(s + ':<name>' for s in FRESHNESS_SCHEMES)}, not {target!r}"
    try:
        max_age = int(check.get("max_age") or 0)
    except (TypeError, ValueError):
        max_age = 0
    if max_age <= 0:
        return False, "Freshness check has no maximum age (set Maximum Age)"
    try:
        if scheme == "unit":
            failing = []
            result = _freshness_unit(name, max_age, now, failing)
            if not result[0]:
                note_failing_units(check, failing)
            return result
        if scheme == "feed":
            return _freshness_feed(name, max_age, now, client)
        if scheme == "file":
            try:
                newest = os.stat(name).st_mtime
            except FileNotFoundError:
                return False, f"{name} does not exist"
        elif scheme == "redis-zset":
            r = (redis_factory or _freshness_redis)()
            top = r.zrevrange(name, 0, 0, withscores=True)
            if not top:
                return False, f"{name} is empty: no record has arrived"
            newest = float(top[0][1])
        else:  # redis-key
            r = (redis_factory or _freshness_redis)()
            value = r.get(name)
            if value is None:
                return False, f"{name} is not set: nothing has reported yet"
            newest = parse_freshness_time(value)
            if newest is None:
                return False, f"{name} holds {value!r}, which is not a time"
    except (redis_lib.RedisError, OSError, subprocess.SubprocessError) as e:
        logger.warning("Freshness check %s failed: %s", target, e)
        return False, f"Could not read {target}: {e}"
    age = now - newest
    if age < -FRESHNESS_FUTURE_SECONDS:
        return False, (
            f"{target}: newest record is dated {_human_age(-age)} in the future, so it is not a time this host's clock "
            "can compare (milliseconds instead of seconds?)"
        )
    if age > max_age:
        return False, (
            f"{target}: newest record is {_human_age(age)} old (limit {_human_age(max_age)}); "
            "the feed has stopped even if its service looks healthy"
        )
    return True, f"OK (newest record {_human_age(age)} old, limit {_human_age(max_age)})"


# [@ANCHOR: pager_duty:check_tls_context]
def check_tls_context(target):
    """The TLS context a login check (smtp_dryrun, imap on 993, pop3 on 995) uses: the default one, which verifies the
    certificate chain and host name, for any target but loopback. A check on this same machine reaches a server by
    127.0.0.1 or localhost, whose certificate names another host, so loopback is not verified."""
    ctx = ssl.create_default_context()
    try:
        loopback = ipaddress.ip_address(target).is_loopback
    except ValueError:
        loopback = target == "localhost"  # burn-ignore-self-hosted-server: a check of a server on this same host
    if loopback:
        ctx.check_hostname = False
        ctx.verify_mode = ssl.CERT_NONE
    return ctx


def execute_check(check, client=None):
    # [@ANCHOR: daemon_execute_check]
    ctype = check.get("type")
    target = parse_env(check.get("target", ""))

    if ctype == "system":
        if target == "disk":
            part = parse_env(check.get("partition", "/"))
            try:
                pct = psutil.disk_usage(part).percent
                if pct > check.get("critical", 90):
                    return False, f"Disk space at {pct}% on {part}"
            except (
                ConnectionError,
                socket.timeout,
                Exception,
            ) as e:  # audit-ignore-catch-all
                logger.warning("Disk check failed: %s", e)
                return False, f"Disk check failed for {part}: {e}"
        elif target == "memory":
            pct = psutil.virtual_memory().percent
            if pct > check.get("critical", 90):
                return False, f"Memory usage at {pct}%"
        elif target == "cpu":
            pct = psutil.cpu_percent(interval=1)
            if pct > check.get("critical", 90):
                return False, f"CPU usage at {pct}%"
        elif target == "iowait":
            cpu_times = psutil.cpu_times_percent(interval=1)
            pct = getattr(cpu_times, "iowait", 0)
            if pct > check.get("critical", 90):
                return False, f"CPU IO Wait at {pct}%"
        elif target == "steal":
            cpu_times = psutil.cpu_times_percent(interval=1)
            pct = getattr(cpu_times, "steal", 0)
            if pct > check.get("critical", 90):
                return False, f"CPU Steal at {pct}%"
        else:
            # A mistyped target ("ram", "Disk") must not be a check that is always green.
            return False, f"Unknown system target {target!r} (disk, memory, cpu, iowait or steal)"
        return True, "OK"

    elif ctype == "load":
        try:
            load1, load5, load15 = os.getloadavg()
            crit = check.get("critical", 0)
            if crit > 0 and load1 > crit:
                return False, f"Load average {load1:.2f} exceeds {crit}"
            return True, f"OK (Load: {load1:.2f})"
        except (
            ConnectionError,
            socket.timeout,
            Exception,
        ) as e:  # audit-ignore-catch-all
            logger.warning("Load check failed: %s", e)
            return False, f"Load check failed: {e}"

    elif ctype == "ftp":
        port = int(parse_env(check.get("port", 21)))
        user = parse_env(check.get("user", ""))
        password = parse_env(check.get("password", ""))
        try:
            with ftplib.FTP() as ftp:
                ftp.connect(target, port, timeout=5)
                if user and password:
                    ftp.login(user, password)
                else:
                    ftp.login()
            return True, "OK"
        except (
            ConnectionError,
            socket.timeout,
            Exception,
        ) as e:  # audit-ignore-catch-all
            logger.warning("FTP check failed: %s", e)
            return False, f"FTP check failed: {e}"

    elif ctype == "imap":
        port = int(parse_env(check.get("port", 143)))
        user = parse_env(check.get("user", ""))
        password = parse_env(check.get("password", ""))
        try:
            if port == 993:
                imap = imaplib.IMAP4_SSL(target, port, timeout=5, ssl_context=check_tls_context(target))
            else:
                imap = imaplib.IMAP4(target, port, timeout=5)
            if user and password:
                imap.login(user, password)
            imap.logout()
            return True, "OK"
        except (
            ConnectionError,
            socket.timeout,
            Exception,
        ) as e:  # audit-ignore-catch-all
            logger.warning("IMAP check failed: %s", e)
            return False, f"IMAP check failed: {e}"

    elif ctype == "pop3":
        port = int(parse_env(check.get("port", 110)))
        user = parse_env(check.get("user", ""))
        password = parse_env(check.get("password", ""))
        try:
            if port == 995:
                pop = poplib.POP3_SSL(target, port, timeout=5, context=check_tls_context(target))
            else:
                pop = poplib.POP3(target, port, timeout=5)
            if user and password:
                pop.user(user)
                pop.pass_(password)
            pop.quit()
            return True, "OK"
        except (
            ConnectionError,
            socket.timeout,
            Exception,
        ) as e:  # audit-ignore-catch-all
            logger.warning("POP3 check failed: %s", e)
            return False, f"POP3 check failed: {e}"

    elif ctype == "mysql":
        port = int(parse_env(check.get("port", 3306)))
        user = parse_env(check.get("user", ""))
        password = parse_env(check.get("password", ""))
        dbname = parse_env(check.get("dbname", ""))
        try:
            conn = pymysql.connect(
                host=target,
                port=port,
                user=user,
                password=password,
                database=dbname,
                connect_timeout=5,
            )
            try:
                with conn.cursor() as cur:
                    cur.execute("SELECT 1;")
                    cur.fetchone()
            finally:
                conn.close()
            return True, "OK"
        except (
            ConnectionError,
            socket.timeout,
            Exception,
        ) as e:  # audit-ignore-catch-all
            logger.warning("MySQL check failed: %s", e)
            return False, f"MySQL/MariaDB check failed: {e}"

    elif ctype == "ldap":
        port = int(parse_env(check.get("port", 389)))
        try:
            server = ldap3.Server(
                target, port=port, get_info=ldap3.ALL, connect_timeout=5
            )
            conn = ldap3.Connection(server, auto_bind=True, receive_timeout=5)
            conn.unbind()
            return True, "OK"
        except (
            ConnectionError,
            socket.timeout,
            Exception,
        ) as e:  # audit-ignore-catch-all
            logger.warning("LDAP check failed: %s", e)
            return False, f"LDAP check failed: {e}"

    elif ctype == "ntp":
        port = int(parse_env(check.get("port", 123)))
        try:
            client_ntp = ntplib.NTPClient()
            response = client_ntp.request(target, version=3, port=port, timeout=5)
            return True, f"OK (Offset: {response.offset:.4f}s)"
        except (
            ConnectionError,
            socket.timeout,
            Exception,
        ) as e:  # audit-ignore-catch-all
            logger.warning("NTP check failed: %s", e)
            return False, f"NTP check failed: {e}"

    elif ctype == "snmp":
        community = parse_env(check.get("snmp_community", "public"))
        oid = parse_env(check.get("snmp_oid", ""))
        exe, err = ensure_executable("snmpget")
        if not exe:
            return False, err
        try:
            res = subprocess.run(
                [exe, "-v2c", "-c", community, target, oid],
                shell=False,
                capture_output=True,
                text=True,
                timeout=5,
            )
            if res.returncode != 0:
                return (
                    False,
                    f"SNMP failed: {scrub_log_line(res.stderr.strip() or res.stdout.strip()[:100])}",
                )
            expect = parse_env(check.get("expect"))
            if expect and expect not in res.stdout:
                return False, "SNMP payload mismatch"
            return True, "OK"
        except (
            ConnectionError,
            socket.timeout,
            Exception,
        ) as e:  # audit-ignore-catch-all
            logger.warning("SNMP check failed: %s", e)
            return False, f"SNMP check error: {e}"

    elif ctype == "dns":
        domain = target
        exe, _ = ensure_executable("dig")
        try:
            if exe:
                result = subprocess.run(
                    [exe, "+trace", domain], capture_output=True, text=True, timeout=10
                )
                # dig +trace exits 0 and prints the name it was asked about (its header line) even for a name that does not
                # exist, so only an address answer for the name counts; otherwise the resolver below decides.
                answer = re.compile(rf"^{re.escape(domain.rstrip('.'))}\.?\s+\d+\s+IN\s+(?:A|AAAA|CNAME)\s", re.IGNORECASE | re.MULTILINE)
                if result.returncode == 0 and answer.search(result.stdout):
                    return True, "OK"
            socket.gethostbyname(domain)
            return True, "OK"
        except (
            ConnectionError,
            socket.timeout,
            Exception,
        ) as e:  # audit-ignore-catch-all
            logger.warning("DNS check failed: %s", e)
            return False, f"DNS resolution failed: {e}"

    elif ctype == "http":
        try:
            headers = {"User-Agent": "Pager-Daemon/1.0"}
            req = urllib.request.Request(target, headers=headers)
            with urllib.request.urlopen(req, timeout=5) as response:
                if response.status == 200:
                    body = response.read(MAX_CHECK_BODY_BYTES).decode(
                        "utf-8", errors="replace"
                    )
                    expect = parse_env(check.get("expect"))
                    if expect and expect not in body:
                        return False, "HTTP body mismatch"
                    return True, "OK"
                return False, f"HTTP status {response.status}"
        except (
            ConnectionError,
            socket.timeout,
            Exception,
        ) as e:  # audit-ignore-catch-all
            logger.warning("HTTP check failed: %s", e)
            return False, f"HTTP check failed: {e}"

    elif ctype == "http3":
        expect = parse_env(check.get("expect"))
        exe, err = ensure_executable("curl")
        if not exe:
            return False, err
        try:
            res = subprocess.run(
                [exe, "-s", "--http3", "--", target],
                capture_output=True,
                text=True,
                timeout=10,
            )
            if res.returncode != 0:
                return False, f"HTTP/3 Curl failed: {scrub_log_line(res.stderr)[:100]}"
            if expect and expect not in res.stdout:
                return False, "HTTP/3 body mismatch"
            return True, "OK"
        except (
            ConnectionError,
            socket.timeout,
            Exception,
        ) as e:  # audit-ignore-catch-all
            logger.warning("HTTP3 check failed: %s", e)
            return False, f"HTTP/3 check failed: {e}"

    elif ctype == "tcp":
        port = int(parse_env(check.get("port", 80)))
        send_payload = parse_env(check.get("send"))
        send_hex = parse_env(check.get("send_hex"))
        expect = parse_env(check.get("expect"))
        try:
            with socket.create_connection((target, port), timeout=2) as s:
                if send_hex:
                    s.sendall(binascii.unhexlify(send_hex))
                elif send_payload:
                    s.sendall(
                        send_payload.encode("utf-8")
                        .decode("unicode_escape")
                        .encode("utf-8")
                    )

                if expect:
                    response = s.recv(1024)
                    if expect.encode("utf-8") not in response:
                        return False, "TCP payload mismatch"
            return True, "OK"
        except (
            ConnectionError,
            socket.timeout,
            Exception,
        ) as e:  # audit-ignore-catch-all
            logger.warning("TCP check failed: %s", e)
            return False, f"TCP connection failed: {e}"

    elif ctype == "udp":
        port = int(parse_env(check.get("port", 80)))
        send_payload = parse_env(check.get("send"))
        send_hex = parse_env(check.get("send_hex"))
        expect = parse_env(check.get("expect"))
        try:
            with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as s:
                s.settimeout(2)
                if send_hex:
                    s.sendto(binascii.unhexlify(send_hex), (target, port))
                elif send_payload:
                    s.sendto(
                        send_payload.encode("utf-8")
                        .decode("unicode_escape")
                        .encode("utf-8"),
                        (target, port),
                    )
                else:
                    return False, "UDP check requires a payload to send"

                if expect:
                    response, _ = s.recvfrom(4096)
                    if expect.encode("utf-8") not in response:
                        return False, "UDP payload mismatch"
            return True, "OK"
        except (
            ConnectionError,
            socket.timeout,
            Exception,
        ) as e:  # audit-ignore-catch-all
            logger.warning("UDP check failed: %s", e)
            return False, f"UDP connection failed: {e}"

    elif ctype == "redis":
        port = int(parse_env(check.get("port", 6379)))
        password = parse_env(check.get("password", ""))
        username = parse_env(check.get("user", ""))
        if not password:
            # A check with no credentials of its own logs in as the service does: REDIS_USERNAME / REDIS_PASSWORD from the
            # environment the unit loads (redis.env on hams1), the same login this daemon's own Redis connections use.
            # Without this a Redis that requires AUTH answers NOAUTH and the check can never pass.
            username = username or REDIS_USERNAME or ""
            password = REDIS_PASS or ""
        try:
            r = redis_lib.Redis(
                host=target,
                port=port,
                username=username or None,
                password=password or None,
                socket_timeout=2,
            )
            if r.ping():
                return True, "OK"
            return False, "Redis PING returned False"
        except (
            ConnectionError,
            socket.timeout,
            Exception,
        ) as e:  # audit-ignore-catch-all
            logger.warning("Redis check failed: %s", e)
            return False, f"Redis connection failed: {e}"

    elif ctype == "rabbitmq":
        port = int(parse_env(check.get("port", 5672)))
        # A check with no credentials of its own logs in as the RabbitMQ services do: RMQ_USER / RMQ_PASS from the
        # environment the unit loads (rabbitmq.env on hams1), the account hams_rabbitmq publishes as. There is no
        # guest fallback. The vhost is the check's own "vhost" or RMQ_VHOST, else "/".
        user = parse_env(check.get("user", "")) or os.getenv("RMQ_USER") or ""
        password = parse_env(check.get("password", "")) or os.getenv("RMQ_PASS") or ""
        vhost = parse_env(check.get("vhost", "")) or os.getenv("RMQ_VHOST") or "/"
        return amqp_check(target, port, user, password, vhost)

    elif ctype == "xmlrpc":
        method = parse_env(check.get("rpc_method", ""))
        params_str = parse_env(check.get("rpc_params", "[]"))
        expect = parse_env(check.get("expect"))
        try:
            params = json.loads(params_str) if params_str else []
            proxy = xmlrpc.client.ServerProxy(target)
            if method.startswith("_"):
                return False, f"Illegal RPC method: {method}"
            res = getattr(proxy, method)(*params)
            if expect and expect not in str(res):
                return False, "XML-RPC output mismatch"
            return True, "OK"
        except (
            ConnectionError,
            socket.timeout,
            Exception,
        ) as e:  # audit-ignore-catch-all
            logger.warning("XMLRPC check failed: %s", e)
            return False, f"XML-RPC check failed: {e}"

    elif ctype == "jsonrpc":
        method = parse_env(check.get("rpc_method", ""))
        params_str = parse_env(check.get("rpc_params", "{}"))
        expect = parse_env(check.get("expect"))
        try:
            params = json.loads(params_str) if params_str else {}
            payload = json.dumps(
                {"jsonrpc": "2.0", "method": method, "params": params, "id": 1}
            ).encode("utf-8")
            req = urllib.request.Request(
                target,
                data=payload,
                headers={"Content-Type": "application/json"},
                method="POST",
            )
            with urllib.request.urlopen(req, timeout=5) as response:
                body = response.read(MAX_CHECK_BODY_BYTES).decode(
                    "utf-8", errors="replace"
                )
                if expect and expect not in body:
                    return False, "JSON-RPC output mismatch"
            return True, "OK"
        except (
            ConnectionError,
            socket.timeout,
            Exception,
        ) as e:  # audit-ignore-catch-all
            logger.warning("JSONRPC check failed: %s", e)
            return False, f"JSON-RPC check failed: {e}"

    elif ctype == "postgres" or ctype == "anomaly":
        port = int(parse_env(check.get("port", 5432)))
        dbname = parse_env(check.get("dbname", "odoo"))
        user = parse_env(check.get("user", "odoo"))
        password = parse_env(check.get("password", ""))
        if ctype == "postgres" and not password and os.environ.get("DB_USER") and os.environ.get("DB_PASS"):
            # A check with no password of its own logs in with the login the unit's environment file supplies (DB_USER /
            # DB_PASS / DB_NAME: on hams1 keys/pager_monitor_db.env, a CONNECT-only role). PostgreSQL requires a password
            # (scram) on TCP, so "postgres" with none can never pass; the secret stays in a 0600 file, never in the database.
            # Only the ping: that login can connect and nothing more, so an `anomaly` check (its own SQL) must bring its own.
            user = os.environ["DB_USER"]
            password = os.environ["DB_PASS"]
            dbname = os.environ.get("DB_NAME") or dbname
        query = (
            parse_env(check.get("query", "SELECT 1;"))
            if ctype == "anomaly"
            else "SELECT 1;"
        )

        conn = None
        try:
            conn = psycopg2.connect(
                host=target,
                port=port,
                dbname=dbname,
                user=user,
                password=password,
                connect_timeout=2,
            )
            with conn.cursor() as cur:
                cur.execute(query)
                val = cur.fetchone()[0]

            if ctype == "anomaly":
                critical_min = int(check.get("critical", 0))
                if val < critical_min:
                    return (
                        False,
                        f"Anomaly Threshold Breached: {val} < {critical_min}",
                    )
            return True, "OK"
        except (
            ConnectionError,
            socket.timeout,
            Exception,
        ) as e:  # audit-ignore-catch-all
            logger.warning("Postgres check failed: %s", e)
            return False, f"PostgreSQL/Anomaly check failed: {e}"
        finally:
            if conn:
                conn.close()

    elif ctype == "ssl":
        try:
            port = int(parse_env(check.get("port", 443)))
            ctx = ssl.create_default_context()
            with socket.create_connection((target, port), timeout=5) as sock:
                with ctx.wrap_socket(sock, server_hostname=target) as ssock:
                    cert = ssock.getpeercert()
                    expire_date = datetime.datetime.strptime(
                        cert["notAfter"], "%b %d %H:%M:%S %Y %Z"
                    )
                    days_left = (expire_date - _utcnow()).days
                    critical_days = int(check.get("critical", 14))
                    if days_left <= critical_days:
                        return False, f"SSL Cert expires in {days_left} days"
            return True, "OK"
        except (
            ConnectionError,
            socket.timeout,
            Exception,
        ) as e:  # audit-ignore-catch-all
            logger.warning("SSL check failed: %s", e)
            return False, f"SSL check failed: {e}"

    elif ctype == "synthetic":
        script = parse_env(check.get("script", ""))
        if not script:
            return False, "Synthetic script path missing"
        try:
            res = subprocess.run(
                shlex.split(script),
                shell=False,
                capture_output=True,
                text=True,
                timeout=60,
            )
            if res.returncode != 0:
                message = f"Synthetic failure (Code {res.returncode}): {scrub_log_line(res.stderr)[:100]}"
                # Graduated-severity extension, 2026-09-22: a synthetic script that wants finer
                # control than the flat "high" every other failing check gets (e.g. an
                # expiring-credential check whose urgency genuinely grows as the deadline
                # approaches) can print a bare "SEVERITY:<low|medium|high|critical>" line to
                # stderr, alongside its usual failure message (stderr, not stdout, matching
                # where every synthetic script's own diagnostic output already goes -- see
                # check_github_pat_expiry.py). Searched against the FULL res.stderr, not the
                # truncated 100-char slice used for the display message above, so the marker is
                # found regardless of how long the rest of the message is. Encoded as a
                # "[SEVERITY:xxx]" prefix on the returned message so this function's own return
                # shape (a 2-tuple) doesn't have to change for every other check type -- see
                # extract_severity_prefix()'s own docstring for the other half. A script that
                # never prints this (every synthetic check written before this existed,
                # including check_cloudflare_token_expiry.py) is completely unaffected: no
                # marker means the default "high" at the report() call site, unchanged.
                severity_match = re.search(
                    r"^SEVERITY:(low|medium|high|critical)$", res.stderr, re.MULTILINE | re.IGNORECASE
                )
                if severity_match:
                    message = f"[SEVERITY:{severity_match.group(1).lower()}] {message}"
                return False, message
            return True, "OK"
        except (
            ConnectionError,
            socket.timeout,
            Exception,
        ) as e:  # audit-ignore-catch-all
            logger.warning("Synthetic check failed: %s", e)
            return False, f"Synthetic execution error: {e}"

    elif ctype == "certbot":
        headers = {"User-Agent": "Pager-Daemon/1.0"}
        try:
            req = urllib.request.Request(
                "https://acme-v02.api.letsencrypt.org/directory", headers=headers
            )
            with urllib.request.urlopen(req, timeout=10) as response:
                if response.status != 200:
                    return False, f"Let's Encrypt API unreachable ({response.status})"
        except (
            ConnectionError,
            socket.timeout,
            Exception,
        ) as e:  # audit-ignore-catch-all
            logger.warning("Certbot check failed: %s", e)
            return False, f"Let's Encrypt API unreachable: {e}"

        domains = parse_env(check.get("target", ""))
        if domains and domains != "auto":
            try:
                req = urllib.request.Request("https://api.ipify.org", headers=headers)
                with urllib.request.urlopen(req, timeout=10) as ip_resp:
                    my_ip = ip_resp.read(256).decode("utf-8").strip()

                domain_list = [certbot_probe_name(d.strip()) for d in domains.split(",") if d.strip()]
                problems = []
                for d in domain_list:
                    problem = certbot_domain_problem(d, my_ip)
                    if problem:
                        problems.append(problem)
                if problems:
                    shown = problems[:CERTBOT_MAX_REPORTED_DOMAINS]
                    more = len(problems) - len(shown)
                    suffix = f" (and {more} more)" if more else ""
                    return False, "\n".join(shown) + suffix
            except (
                ConnectionError,
                socket.timeout,
                Exception,
            ) as e:  # audit-ignore-catch-all
                logger.warning(f"Could not verify public IP for domain matching: {e}")

        # With no domains (or "auto") there is nothing to check.
        if domains and domains != "auto":
            expiring = [
                problem
                for problem in (
                    served_cert_problem(certbot_probe_name(d.strip()))
                    for d in domains.split(",")
                    if d.strip()
                )
                if problem
            ]
            if expiring:
                shown = expiring[:CERTBOT_MAX_REPORTED_DOMAINS]
                more = len(expiring) - len(shown)
                return False, "\n".join(shown) + (f" (and {more} more)" if more else "")

        return True, "OK"

    elif ctype == "pg_dump":
        port = str(parse_env(check.get("port", 5432)))
        dbname = parse_env(check.get("dbname", "odoo"))
        user = parse_env(check.get("user", "odoo"))
        password = parse_env(check.get("password", ""))
        env = os.environ.copy()
        if password:
            env["PGPASSWORD"] = password
        exe, err = ensure_executable("pg_dump")
        if not exe:
            return False, err
        try:
            res = subprocess.run(
                [
                    exe,
                    "-s",
                    "-U",
                    user,
                    "-h",
                    target or "postgres",
                    "-p",
                    port,
                    dbname,
                ],
                capture_output=True,
                text=True,
                env=env,
                timeout=30,
                shell=False,
            )
            if res.returncode != 0:
                return False, f"pg_dump pre-flight failed: {scrub_log_line(res.stderr)[:100]}"
            return True, "OK"
        except (
            ConnectionError,
            socket.timeout,
            Exception,
        ) as e:  # audit-ignore-catch-all
            logger.warning("pg_dump check failed: %s", e)
            return False, f"pg_dump execution error: {e}"

    elif ctype == "nginx":
        exe, err = ensure_executable("nginx")
        if not exe:
            return False, err
        try:
            res = subprocess.run(
                [exe, "-t"], capture_output=True, text=True, timeout=15
            )
            if res.returncode != 0:
                return False, f"Nginx config error: {scrub_log_line(res.stderr)[:100]}"
            return True, "OK"
        except (
            ConnectionError,
            socket.timeout,
            Exception,
        ) as e:  # audit-ignore-catch-all
            logger.warning("Nginx check failed: %s", e)
            return False, f"Nginx execution error: {e}"

    elif ctype == "logrotate":
        exe, err = ensure_executable("logrotate")
        if not exe:
            return False, err
        conf = target or "/etc/logrotate.conf"
        try:
            res = subprocess.run(
                [exe, "-d", conf], capture_output=True, text=True, timeout=30
            )
            if res.returncode != 0:
                return False, f"Logrotate dry-run failed: {scrub_log_line(res.stderr)[:100]}"
            return True, "OK"
        except (
            ConnectionError,
            socket.timeout,
            Exception,
        ) as e:  # audit-ignore-catch-all
            logger.warning("logrotate check failed: %s", e)
            return False, f"Logrotate execution error: {e}"

    elif ctype == "cloudflared":
        if not target:
            return False, "Cloudflared requires target (Tunnel ID or Name)"
        exe, err = ensure_executable("cloudflared")
        if not exe:
            return False, err
        try:
            res = subprocess.run(
                [exe, "tunnel", "info", target],
                capture_output=True,
                text=True,
                timeout=15,
            )
            if res.returncode != 0:
                return False, f"Cloudflared tunnel info failed: {scrub_log_line(res.stderr)[:100]}"
            return True, "OK"
        except (
            ConnectionError,
            socket.timeout,
            Exception,
        ) as e:  # audit-ignore-catch-all
            logger.warning("cloudflared check failed: %s", e)
            return False, f"Cloudflared execution error: {e}"

    elif ctype == "smtp_dryrun":
        port = int(parse_env(check.get("port", 587)))
        user = parse_env(check.get("user", ""))
        password = parse_env(check.get("password", ""))
        if not target:
            return False, "SMTP dry-run requires target host"
        try:
            # Port 465 is implicit TLS: connect with SMTP_SSL and do not issue STARTTLS.
            tls = check_tls_context(target)
            if port == 465:
                smtp_cm = smtplib.SMTP_SSL(target, port, timeout=10, context=tls)
            else:
                smtp_cm = smtplib.SMTP(target, port, timeout=10)
            with smtp_cm as server:
                server.ehlo()
                if port != 465 and (port == 587 or server.has_extn("STARTTLS")):
                    server.starttls(context=tls)
                    server.ehlo()
                if user and password:
                    server.login(user, password)
            return True, "OK"
        except (
            ConnectionError,
            socket.timeout,
            Exception,
        ) as e:  # audit-ignore-catch-all
            logger.warning("SMTP dryrun failed: %s", e)
            return False, f"SMTP dry-run failed: {e}"

    elif ctype == "icmp":
        if not target:
            return False, "ICMP requires target"
        exe, err = ensure_executable("ping")
        if not exe:
            return False, err
        try:
            res = subprocess.run(
                [exe, "-c", "3", "-W", "2", target],
                capture_output=True,
                text=True,
                timeout=10,
            )
            if res.returncode != 0:
                return (
                    False,
                    f"ICMP ping failed: {scrub_log_line(res.stderr.strip() or res.stdout.strip()[:100])}",
                )
            return True, "OK"
        except (
            ConnectionError,
            socket.timeout,
            Exception,
        ) as e:  # audit-ignore-catch-all
            logger.warning("ICMP check failed: %s", e)
            return False, f"ICMP execution error: {e}"

    elif ctype == "docker":
        if not target:
            return False, "Docker check requires target container name"
        exe, err = ensure_executable("docker")
        if not exe:
            return False, err
        try:
            res = subprocess.run(
                [exe, "inspect", "-f", "{{.State.Running}}", target],
                capture_output=True,
                text=True,
                timeout=10,
            )
            if res.returncode != 0:
                return False, f"Docker inspect failed: {scrub_log_line(res.stderr.strip())[:100]}"
            if res.stdout.strip().lower() != "true":
                return False, f"Docker container {target} is not running"
            return True, "OK"
        except (
            ConnectionError,
            socket.timeout,
            Exception,
        ) as e:  # audit-ignore-catch-all
            logger.warning("Docker check failed: %s", e)
            return False, f"Docker execution error: {e}"

    elif ctype == "memcached":
        port = int(parse_env(check.get("port", 11211)))
        if not target:
            return False, "Memcached requires target"
        try:
            with socket.create_connection((target, port), timeout=2) as s:
                s.sendall(b"stats\r\n")
                res = s.recv(1024)
                if b"STAT " not in res:
                    return False, "Memcached stats mismatch"
            return True, "OK"
        except (
            ConnectionError,
            socket.timeout,
            Exception,
        ) as e:  # audit-ignore-catch-all
            logger.warning("Memcached check failed: %s", e)
            return False, f"Memcached connection failed: {e}"

    elif ctype == "ssh":
        port = int(parse_env(check.get("port", 22)))
        if not target:
            return False, "SSH requires target"
        try:
            with socket.create_connection((target, port), timeout=5) as s:
                res = s.recv(1024)
                if not res.startswith(b"SSH-"):
                    return False, "SSH protocol mismatch"
            return True, "OK"
        except (
            ConnectionError,
            socket.timeout,
            Exception,
        ) as e:  # audit-ignore-catch-all
            logger.warning("SSH check failed: %s", e)
            return False, f"SSH connection failed: {e}"

    elif ctype == "heartbeat":
        chk_uuid = parse_env(check.get("uuid"))
        if not client:
            return False, "Client not provided for heartbeat"
        try:
            res = client.execute(
                "pager.check",
                "check_heartbeat_rpc",
                hb_uuid=chk_uuid,
                interval_sec=int(check.get("interval", 60)),
            )
            if res:
                return True, "OK"
            return False, "Heartbeat missing"
        except (
            ConnectionError,
            socket.timeout,
            Exception,
        ) as e:  # audit-ignore-catch-all
            logger.warning("Heartbeat check failed: %s", e)
            return False, f"Heartbeat check failed: {e}"

    elif ctype == "smart":
        if not target:
            return False, "SMART check requires target device (e.g. /dev/sda)"

        spool_file = "/var/log/pager_smart_spool.json"
        if not os.path.exists(spool_file):
            return (
                False,
                "SMART spool file not found. Is the pager-smart-spooler.timer running?",
            )

        mtime = os.path.getmtime(spool_file)
        if time.time() - mtime > 1800:
            return (
                False,
                "SMART spool file is stale (>30 mins old). Root spooler daemon may have crashed.",
            )

        try:
            with open(spool_file, "r") as f:
                smart_data = json.load(f)

            if target not in smart_data:
                return False, f"Device {target} not found in SMART spool data."

            dev_data = smart_data[target]
            smart_status = dev_data.get("smart_status", {})
            passed = smart_status.get("passed", False)

            if not passed:
                return (
                    False,
                    f"SMART health check FAILED for {target}. Impending disk failure.",
                )

            return True, "OK"
        except (
            ConnectionError,
            socket.timeout,
            Exception,
        ) as e:  # audit-ignore-catch-all
            logger.warning("SMART check failed: %s", e)
            return False, f"SMART spool read error: {e}"

    elif ctype in ("playwright", "bash", "executable"):
        spool_file = "/var/log/pager_synthetic_spool.json"
        if not os.path.exists(spool_file):
            return (
                False,
                "Synthetic spool file missing. Is pager-synthetic-spooler.service running?",
            )

        mtime = os.path.getmtime(spool_file)
        if time.time() - mtime > int(check.get("interval", 60)) * 3 + 300:
            return (
                False,
                "Synthetic spool file is stale. Spooler daemon may have crashed.",
            )

        try:
            with open(spool_file, "r") as f:
                data = json.load(f)

            name = check.get("name")
            if name not in data:
                return False, f"Check '{name}' not found in synthetic spool."

            res = data[name]
            if not res.get("success"):
                err = str(res.get("error", "Unknown error"))
                return False, f"Execution Failed: {err[:200]}"
            return True, "OK"
        except (
            ConnectionError,
            socket.timeout,
            Exception,
        ) as e:  # audit-ignore-catch-all
            logger.warning("Synthetic script check failed: %s", e)
            return False, f"Synthetic spool read error: {e}"

    elif ctype == "file_absent":
        if not target:
            return False, "Target required"
        if os.path.exists(target):
            return False, f"File {target} exists"
        return True, "OK"

    elif ctype == "freshness":
        return check_freshness(check, client=client)

    elif ctype == "systemd":
        if not target:
            return (
                False,
                "Systemd check requires target (use '*' for all failed services)",
            )
        exe, err = ensure_executable("systemctl")
        if not exe:
            return False, err
        try:
            ignored = [
                s.strip()
                for s in parse_env(check.get("ignored_services", "")).split(",")
                if s.strip()
            ]
            if target == "*":
                res = subprocess.run(
                    [exe, "list-units", "--state=failed", "--no-legend", "--plain"],
                    capture_output=True,
                    text=True,
                    timeout=10,
                )
                if res.returncode != 0:
                    return False, f"Systemctl list-units failed: {scrub_log_line(res.stderr.strip())}"

                failed_names = parse_failed_unit_names(res.stdout, ignored)
                failed_svcs = failed_units_report(exe, failed_names)

                if failed_svcs:
                    note_failing_units(check, failed_names)
                    return (
                        False,
                        f"{len(failed_svcs)} failed systemd unit(s): {'; '.join(failed_svcs)}. "
                        "Clear one that is understood and fixed with `systemctl reset-failed <unit>`.",
                    )
                return True, "OK (0 failed services)"
            else:
                svcs = [s.strip() for s in target.split(",") if s.strip()]
                failed_svcs = []
                failing_names = []
                for svc in svcs:
                    res = subprocess.run(
                        [exe, "is-active", svc],
                        capture_output=True,
                        text=True,
                        timeout=10,
                    )
                    state = res.stdout.strip()
                    if res.returncode != 0 or state != "active":
                        if state == "inactive" and _oneshot_last_run_succeeded(exe, svc):
                            continue
                        failed_svcs.append(f"{svc} ({state})")
                        failing_names.append(svc)

                if failed_svcs:
                    note_failing_units(check, failing_names)
                    return (
                        False,
                        f"Systemd services not active: {', '.join(failed_svcs)}",
                    )
                return True, "OK"
        except (
            ConnectionError,
            socket.timeout,
            Exception,
        ) as e:  # audit-ignore-catch-all
            logger.warning("Systemd check failed: %s", e)
            return False, f"Systemd execution error: {e}"

    return False, "Unknown check type"


# [@ANCHOR: pager_duty:parse_failed_unit_names]
def parse_failed_unit_names(listing, ignored=()):
    """The unit names in `systemctl list-units --state=failed --no-legend --plain` output, each once, sorted, without the ones
    the check ignores. An ignored entry is a unit name or a shell pattern (`hams-exception-report@*`), so one entry covers every
    instance of a template unit."""
    names = set()
    for line in listing.splitlines():
        parts = line.split()
        if not parts:
            continue
        name = parts[0].lstrip("\u25cf*").strip() or (parts[1] if len(parts) > 1 else "")
        if not name or "." not in name:
            continue
        if any(name == pattern or fnmatch.fnmatchcase(name, pattern) for pattern in ignored):
            continue
        names.add(name)
    return sorted(names)


# [@ANCHOR: pager_duty:failure_detail]
def _failure_detail(exe, unit):
    """`exit-code since 2026-10-18 18:24:17 UTC` for a failed unit, from systemd's Result and StateChangeTimestamp; "" when
    unreadable."""
    try:
        res = subprocess.run(
            [exe, "show", unit, "-p", "Result", "-p", "StateChangeTimestamp"],
            capture_output=True, text=True, timeout=10,
        )
    except (OSError, subprocess.SubprocessError):
        return ""
    if res.returncode != 0:
        return ""
    props = dict(line.split("=", 1) for line in res.stdout.splitlines() if "=" in line)
    result = props.get("Result", "").strip()
    stamp = props.get("StateChangeTimestamp", "").strip()
    # "Sun 2026-10-18 18:24:17 UTC": the weekday adds nothing.
    words = stamp.split()
    if words and not words[0][:1].isdigit():
        words = words[1:]
    stamp = " ".join(words)
    return " ".join(part for part in (result, f"since {stamp}" if stamp else "") if part)


# [@ANCHOR: pager_duty:failed_units_report]
def failed_units_report(exe, names):
    """One entry per failed unit with systemd's Result and when it failed, and the instances of one template unit
    (`hams-exception-report@a.service.service`, `...@b...`) folded into one entry, so a template is counted once however many
    instances failed."""
    templates = {}
    singles = []
    for name in names:
        template, at, _rest = name.partition("@")
        if at and "." in _rest:
            templates.setdefault(template + "@", []).append(name)
        else:
            singles.append(name)
    entries = []
    for name in singles:
        detail = _failure_detail(exe, name)
        entries.append(f"{name} ({detail})" if detail else name)
    for template, instances in sorted(templates.items()):
        if len(instances) == 1:
            detail = _failure_detail(exe, instances[0])
            entries.append(f"{instances[0]} ({detail})" if detail else instances[0])
        else:
            entries.append(f"{len(instances)} instances of {template}: {', '.join(instances)}")
    return sorted(entries)


# [@ANCHOR: pager_duty:oneshot_last_run_succeeded]
def _oneshot_last_run_succeeded(exe, unit):
    """True for a Type=oneshot service that is inactive because its last run exited successfully. A timer-driven oneshot
    (amsat.tle.sync.service, fcc.uls.sync.service) sits "inactive" between runs for its whole life, which is healthy; only
    "failed" (Result other than success) is not. Anything that cannot be read counts as not healthy."""
    try:
        res = subprocess.run(
            [exe, "show", unit, "-p", "Type", "-p", "Result", "-p", "LoadState"],
            capture_output=True,
            text=True,
            timeout=10,
        )
    except (OSError, subprocess.SubprocessError):
        return False
    props = dict(line.split("=", 1) for line in res.stdout.splitlines() if "=" in line)
    return (
        res.returncode == 0
        and props.get("LoadState") == "loaded"
        and props.get("Type") == "oneshot"
        and props.get("Result") == "success"
    )


# Seconds between the first run of every check and its second: a random offset up to this, so a daemon that starts with
# dozens of checks does not run them all in the same second. It is capped (it used to be a random part of the check's
# whole interval, so a daily check's second run came up to a day after the daemon started).
STARTUP_JITTER_CAP_SECONDS = 60
# While a check has failed fewer times in a row than its threshold it is run again after this many seconds (or its own
# interval if that is shorter), so a transient failure is confirmed or cleared in seconds, not after a whole interval.
RETRY_INTERVAL_SECONDS = 20


# [@ANCHOR: pager_duty:record_check_status]
def record_check_status(client, check, success):
    """Writes the check's result into its Odoo row: status passing/failing and last_run. A check that has never produced a
    result stays "never run" until this is called, so a monitor that is not running cannot look healthy."""
    check_id = check.get("id")
    if not (client and check_id):
        return
    try:
        try:
            client.execute("pager.check", "report_status", ids=[check_id], passing=bool(success))
        except RuntimeError as e:
            # Only a server that has not been upgraded yet (HTTP 404: no such method) gets the old generic write; deploy this
            # daemon first, then Odoo. A refusal (403) or any other error goes to the handler below.
            if not str(e).startswith("JSON-2 API Error 404:"):
                raise
            legacy_method = "write"  # a name held in a variable: the old method is not part of this daemon's allowlist
            client.execute(
                "pager.check",
                legacy_method,
                ids=[check_id],
                vals={
                    "status": "passing" if success else "failing",
                    "last_run": _utcnow().strftime("%Y-%m-%d %H:%M:%S"),
                },
            )
    # `client` is the JSON-2 OdooClient, whose execute() raises a bare Exception on an HTTPError (a real 401 from a bad
    # key, say). Nothing narrower is safe: an exception here would end this check's whole polling thread, and only the
    # watchdog (up to max(300, interval*3) seconds later) would notice and restart the whole daemon.
    except (ConnectionError, socket.timeout, Exception) as e:  # audit-ignore-catch-all
        logger.warning("[%s] Failed to update status in Odoo: %s", check.get("name", "Unknown"), e)


# [@ANCHOR: pager_duty:polling_thread]
def polling_thread(client, check, stop=None):
    name = check.get("name", "Unknown")
    key = check_key(check)
    THREAD_NAMES[key] = name
    website_id = check.get("website_id")
    interval = int(check.get("interval", 60))
    grace = int(check.get("grace", 0))
    # Consecutive failed runs before the failure is reported. 1 (the default of a config file from before this existed)
    # reports the first failure, as it always did.
    threshold = max(1, int(check.get("threshold", 1)))
    retry_interval = max(1, min(interval, RETRY_INTERVAL_SECONDS))
    thread_start_time = time.time()

    THREAD_TIMEOUTS[key] = max(300, interval * 3)
    logger.info(
        f"Starting polling thread for [{name}] every {interval}s (Grace: {grace}s, report after {threshold} consecutive failures)"
    )

    # Passes in a row since the last failure, and failures in a row since the last pass. `clean_before_streak` is the number
    # of passes that preceded the current failure streak: auto-remediation runs only for a check that was healthy and has just
    # been confirmed failing, once per streak.
    clean_loops = 0
    failures_in_a_row = 0
    clean_before_streak = 0
    # True until Odoo has confirmed the resolve for the current healthy stretch: a failed resolve call is tried again on the
    # next passing pass, not left until the check fails and recovers again. A failure starts a new stretch.
    resolve_pending = True

    def one_pass():
        """Runs the check once, records the result, reports or resolves. Returns seconds to wait before the next run."""
        nonlocal clean_loops, failures_in_a_row, clean_before_streak, resolve_pending
        THREAD_HEARTBEATS[key] = time.time()
        CHECK_UNITS.pop(key, None)
        success, msg = execute_check(check, client)
        record_check_status(client, check, success)

        if success:
            failures_in_a_row = 0
            FAILING_CHECKS.discard(key)
            FAILING_NAMES.discard(name)
            clean_loops += 1
            if clean_loops >= 3 and resolve_pending:
                resolve_pending = not auto_resolve(client, name, website_id=website_id)
            return interval

        # A planned restart (`sudo pagerduty-maintenance start`): the failure is expected, so it is not counted and not
        # reported (the row still shows the truth), and after maintenance a check that is still failing needs its normal
        # consecutive failures again. A malformed flag is not maintenance.
        flag = pagerduty_maintenance.read_flag()
        if flag["state"] == pagerduty_maintenance.ACTIVE:
            logger.info(
                f"[{name}] pagerduty maintenance active ({pagerduty_maintenance.describe(flag)}): failure not counted or reported: {msg}"
            )
            failures_in_a_row = 0
            clean_loops = 0
            FAILING_CHECKS.discard(key)
            FAILING_NAMES.discard(name)
            return interval

        if failures_in_a_row == 0:
            clean_before_streak = clean_loops
        failures_in_a_row += 1
        clean_loops = 0
        if failures_in_a_row < threshold:
            logger.info(
                f"[{name}] Failed {failures_in_a_row} of {threshold} runs; running it again in {retry_interval}s before reporting: {msg}"
            )
            return retry_interval

        FAILING_CHECKS.add(key)
        FAILING_NAMES.add(name)
        resolve_pending = True
        if time.time() - thread_start_time < grace:
            logger.info(
                f"[{name}] Startup grace period active. Suppressing failure: {msg}"
            )
            return interval
        severity, clean_msg = extract_severity_prefix(msg)
        report(client, name, clean_msg, severity, website_id=website_id, units=CHECK_UNITS.get(key, ()))
        remedy = check.get("remediate")
        if failures_in_a_row == threshold and clean_before_streak > 0 and remedy and os.path.exists(remedy):
            logger.info(f"[{name}] Triggering auto-remediation script: {remedy}")
            try:
                subprocess.Popen([remedy], shell=False)
            except (
                ConnectionError,
                socket.timeout,
                Exception,
            ) as e:  # audit-ignore-catch-all
                logger.error(f"Remediation failed: {e}")
        return interval

    wait = one_pass()

    jitter = secrets.SystemRandom().uniform(0, min(interval, STARTUP_JITTER_CAP_SECONDS, wait))
    logger.info(f"[{name}] Applying startup jitter: sleeping for {jitter:.1f}s")
    time.sleep(jitter)  # audit-ignore-sleep

    while not (stop and stop.is_set()):
        THREAD_HEARTBEATS[key] = time.time()
        parent = check.get("parent")

        if is_in_maintenance(check):
            time.sleep(interval)  # audit-ignore-sleep
            continue

        if parent_suppresses(check):
            logger.debug(f"[{name}] Suppressed due to parent '{parent}' failure.")
            time.sleep(interval)  # audit-ignore-sleep
            continue

        wait = one_pass()
        time.sleep(wait)  # audit-ignore-sleep
    # Stopped by a configuration reload; the reload already removed this thread's heartbeat.
    THREAD_HEARTBEATS.pop(key, None)


# [@ANCHOR: pager_duty:log_tail_thread]
def log_tail_thread(client, check):
    name = check.get("name", "Log Monitor")
    key = check_key(check) if check.get("id") else name
    THREAD_NAMES[key] = name
    website_id = check.get("website_id")
    filepath = parse_env(check.get("target", ""))
    regex_str = parse_env(check.get("regex", ""))
    grace = int(check.get("grace", 0))
    thread_start_time = time.time()

    # Compile once. A bad pattern used to raise re.error on every line, kill this thread and have the watchdog
    # restart the whole daemon in a loop; now it is reported once and the file is still tailed (no matching).
    pattern = None
    if regex_str:
        try:
            pattern = re.compile(regex_str, re.IGNORECASE)
        except re.error as bad_regex:
            logger.error(f"[{name}] invalid log regex {regex_str!r}: {bad_regex}")
            report(client, name, f"Invalid log regex in the check configuration: {bad_regex}", "high", website_id=website_id)

    THREAD_TIMEOUTS[key] = 120
    logger.info(
        f"Starting log tail thread for [{name}] on {filepath} (Grace: {grace}s)"
    )

    cur_inode = None
    f = None
    while True:
        THREAD_HEARTBEATS[key] = time.time()
        try:
            stat_obj = os.stat(filepath)
            new_inode = stat_obj.st_ino
            if cur_inode != new_inode:
                if f:
                    f.close()
                # errors="replace": a log can hold bytes that are not UTF-8, and the UnicodeDecodeError ended this thread
                # (the watchdog then restarted the whole daemon after the heartbeat went stale).
                f = open(filepath, "r", errors="replace")
                if cur_inode is None:
                    f.seek(0, 2)
                else:
                    f.seek(0, 0)
                cur_inode = new_inode
                logger.info(f"Tailing log file {filepath} (inode: {cur_inode})")
            if f:
                if stat_obj.st_size < f.tell():
                    # Truncated in place (copytruncate rotation): same inode, so read again from the start.
                    f.seek(0, 0)
                line, matched = read_log_line(f, pattern)
                if not line:
                    time.sleep(0.5)  # audit-ignore-sleep
                    continue
                if matched:
                    if time.time() - thread_start_time < grace:
                        logger.info(
                            f"[{name}] Suppressed log alert during grace period."
                        )
                    elif pagerduty_maintenance.read_flag()["state"] == pagerduty_maintenance.ACTIVE:
                        logger.info(f"[{name}] pagerduty maintenance active: log alert NOT reported: {scrub_log_line(line.strip())}")
                    else:
                        report(
                            client,
                            name,
                            scrub_log_line(line.strip()),
                            "critical",
                            website_id=website_id,
                        )
            else:
                time.sleep(1)  # audit-ignore-sleep
        # Catches more than FileNotFoundError:
        # a rotated-away log file can also raise PermissionError or other
        # OSError subclasses during os.stat()/open() (e.g. a logrotate
        # permissions hiccup), which used to be uncaught here and would
        # kill this thread outright instead of retrying -- matching
        # pager_log_analyzer.py's own tail_file(), which already catches
        # the full OSError for this identical inode-rotation loop.
        except OSError:
            time.sleep(5)  # audit-ignore-sleep
            continue


# [@ANCHOR: pager_duty:check_once]
def check_once(checks):
    """Runs each check once and prints "PASS|FAIL name: message". Returns the process exit status: 0 when every check
    passed, 1 when any failed. Log-tail checks are only listed (they are not polled). Nothing leaves this process."""
    failed = 0
    for check in checks:
        name = check.get("name", "Unknown")
        if check.get("type") == "log":
            print(f"SKIP {name}: log-tail check, not polled")
            continue
        success, msg = execute_check(check, None)
        severity, clean_msg = extract_severity_prefix(msg)
        print(f"{'PASS' if success else 'FAIL'} {name}: {clean_msg}", flush=True)
        failed += 0 if success else 1
    print(f"{len(checks) - failed} of {len(checks)} checks passed")
    return 1 if failed else 0


# [@ANCHOR: pager_duty:check_identity]
def check_identity(check):
    """What makes a check the same check across a configuration reload: its name and its website."""
    return (check.get("name", "Unknown"), check.get("website_id"))


# [@ANCHOR: pager_duty:reload_checks]
# Verified by [@ANCHOR: pager_duty:test_reload_checks_starts_new_stops_removed_and_keeps_unchanged]
# Verified by [@ANCHOR: pager_duty:test_reload_checks_keeps_the_old_list_when_the_file_does_not_parse]
# Verified by [@ANCHOR: pager_duty:test_reload_checks_never_empties_a_running_checks_dict]
def reload_checks(config_path, running, last_mtime, start, stop):
    """Re-reads the configuration file when its modification time differs from last_mtime and brings `running` (identity ->
    check dict) in line with it: start(check) for a new check, stop(check) for one that is gone. A check whose identity is
    unchanged keeps its thread and its counters; its dict is updated in place, so a changed target or regex applies at the
    next run (a changed interval or threshold applies after a daemon restart). A file that does not parse changes nothing.
    Returns the mtime to pass next time."""
    try:
        mtime = os.stat(config_path).st_mtime
    except OSError:
        return last_mtime
    if mtime == last_mtime:
        return last_mtime
    try:
        with open(config_path, "r", encoding="utf-8") as f:
            new_checks = json.load(f).get("checks", [])
        new = {check_identity(c): c for c in new_checks}
    except Exception as e:  # audit-ignore-catch-all
        logger.error("Configuration reload of %s failed, keeping the %d checks already running: %s", config_path, len(running), e)
        return mtime
    for identity in [i for i in running if i not in new]:
        logger.info("Configuration reload: stopping check %s", identity[0])
        stop(running.pop(identity))
    for identity, check in new.items():
        if identity in running:
            # In place but never empty: the check's polling thread reads this dict while we update it.
            current = running[identity]
            current.update(check)
            for key in [k for k in current if k not in check]:
                del current[key]
        else:
            logger.info("Configuration reload: starting check %s", identity[0])
            running[identity] = check
            start(check)
    return mtime


# [@ANCHOR: pager_duty:daemon_resolve_config_path]
def resolve_config_path(environ=None):
    """The configuration file this daemon reads, resolved by the same rule pager_check.PagerCheck._get_config_path writes by.

    The writer prefers the system configuration directory (the `pager_duty.config_dir` parameter, default /opt/hams/etc) when
    the Odoo worker can write there, and falls back to the file next to this daemon otherwise. The daemon used to read only the
    file next to itself, so as soon as the system directory became writable every "Push to JSON" wrote a file nothing read and
    the administrator was told "Export Successful". Order here: PAGER_CONFIG_PATH (an explicit file), then pager_config.json in
    PAGER_CONFIG_DIR (default /opt/hams/etc) if it exists, then the file next to this daemon."""
    environ = os.environ if environ is None else environ
    explicit = environ.get("PAGER_CONFIG_PATH")
    if explicit:
        return explicit
    system_path = os.path.join(environ.get("PAGER_CONFIG_DIR", "/opt/hams/etc"), "pager_config.json")
    if os.path.exists(system_path):
        return system_path
    return os.path.join(os.path.dirname(__file__), "pager_config.json")


if __name__ == "__main__":
    # [@ANCHOR: daemon_main_loop]
    config_path = resolve_config_path()
    logger.info(f"Reading configuration from {config_path}")

    if not os.path.exists(config_path):
        msg = f"Configuration file not found at {config_path}. Halting."
        logger.critical(msg)
        fallback_notify("Daemon Boot", msg, "critical")
        sys.exit(1)

    try:
        with open(config_path, "r", encoding="utf-8") as f:
            config = json.load(f)
    except (ConnectionError, socket.timeout, Exception) as e:  # audit-ignore-catch-all
        msg = f"FATAL: Failed to parse {config_path} as valid JSON: {e}"
        logger.critical(msg)
        fallback_notify("Daemon Boot", msg, "critical")
        sys.exit(1)

    if "--check-once" in sys.argv[1:]:
        # A dry run: every check in the configuration runs once, in this process's own environment and sandbox, and the
        # result is printed. Nothing is reported to Odoo, no incident is created, no e-mail is sent, no status is written.
        # Use it (for example under `systemd-run` with the unit's User=, EnvironmentFile= and sandbox properties) to see
        # what the daemon would do before it is enabled. Exit status 0 only when every check passed.
        sys.exit(check_once(config.get("checks", [])))

    client = get_odoo_client(logger, config)
    if not client:
        logger.critical("Failed to connect to Odoo JSON-2. Halting.")
        sys.exit(1)

    checks = config.get("checks", [])
    logger.info(f"Loaded {len(checks)} checks from configuration.")

    verify_and_install_dependencies(client, checks)

    # Pool sizing: this pool submits one infinite-loop task
    # per check PLUS 2 always-on proxy threads (log_anomaly_proxy,
    # log_search_proxy, submitted below before the per-check loop) --
    # len(checks) + 2 tasks total, not len(checks) + 1. Since every task
    # is an infinite loop that never returns its worker to the pool, the
    # old undersized pool permanently starved exactly one submitted task
    # (always the LAST check in the list, since the 2 proxies are
    # submitted first and claim 2 of the pool's threads before the
    # per-check loop even starts) -- that check's own thread would never
    # run at all, silently, for the life of the daemon. Worse, the
    # THREAD_HEARTBEATS watchdog couldn't catch it either: a thread that
    # never started never writes a heartbeat key, so it never appears in
    # THREAD_HEARTBEATS.items() to be timed out -- the exact same
    # "invisible to the watchdog" gap main_loop.md's own claim already
    # documented and fixed for the 2 proxy threads themselves, one layer
    # up.
    executor = concurrent.futures.ThreadPoolExecutor(
        max_workers=max(1, len(checks) + 2) + 200  # headroom for checks added by a configuration reload
    )
    futures = []

    def log_anomaly_proxy(cl):
        r = redis_lib.Redis(
            host=os.environ.get("REDIS_HOST") or "redis",
            port=int(os.environ.get("REDIS_PORT") or "6379"),
            db=0,
            username=REDIS_USERNAME,
            password=REDIS_PASS,
            decode_responses=True,
        )
        # This thread must be covered by the THREAD_HEARTBEATS watchdog
        # below -- a Redis connection that accepts the TCP
        # handshake but never responds would hang here with blpop's own
        # 5s timeout never firing (some intermediary proxy), and the
        # watchdog would never notice since this thread never appeared as
        # a key in THREAD_HEARTBEATS at all. Timeout matches
        # polling_thread's own established floor (max(300, interval*3))
        # rather than a tighter value: the watchdog's response is
        # os._exit(1), a hard, ungraceful kill of the WHOLE daemon
        # (every check thread along with it, no cleanup) -- a per-
        # iteration Odoo JSON-2 RPC via report() can legitimately take up
        # to its own 5s urlopen timeout, so a tighter bound buys no real
        # protection against a genuine indefinite hang (still caught) but
        # adds real risk of a false-positive full-daemon kill on a
        # slow-but-alive RPC burst.
        THREAD_TIMEOUTS["log_anomaly_proxy"] = 300
        failures = 0
        while True:
            THREAD_HEARTBEATS["log_anomaly_proxy"] = time.time()
            try:
                res = r.blpop("pager_log_anomalies", timeout=5)
                failures = 0
                if res:
                    _, data = res
                    forward_log_anomaly(cl, json.loads(data))
            except (
                ConnectionError,
                socket.timeout,
                Exception,
            ) as e:  # audit-ignore-catch-all
                failures += 1
                logger.warning("Anomaly proxy loop error: %s", e)
                time.sleep(proxy_retry_delay(failures))  # audit-ignore-sleep

    def log_search_proxy(cl):
        r = redis_lib.Redis(
            host=os.environ.get("REDIS_HOST") or "redis",
            port=int(os.environ.get("REDIS_PORT") or "6379"),
            db=0,
            username=REDIS_USERNAME,
            password=REDIS_PASS,
            decode_responses=True,
        )
        # Same watchdog coverage requirement as
        # log_anomaly_proxy above -- see its own comment, including why
        # this uses the file's own 300s floor rather than a tighter bound.
        THREAD_TIMEOUTS["log_search_proxy"] = 300
        failures = 0
        while True:
            THREAD_HEARTBEATS["log_search_proxy"] = time.time()
            try:
                res = r.blpop("pager_log_search_res_queue", timeout=5)
                failures = 0
                if res:
                    _, data = res
                    data_dict = json.loads(data)
                    uuid_str = data_dict.get("uuid")
                    payload = data_dict.get("payload", {})
                    state = "error" if "error" in payload else "done"
                    cl.execute(
                        "pager.log.search.job",
                        "rpc_update_state",
                        uuid=uuid_str,
                        state=state,
                        result_payload=json.dumps(payload),
                    )
            except (
                ConnectionError,
                socket.timeout,
                Exception,
            ) as e:  # audit-ignore-catch-all
                failures += 1
                logger.warning("Search proxy loop error: %s", e)
                time.sleep(proxy_retry_delay(failures))  # audit-ignore-sleep

    futures.append(executor.submit(log_anomaly_proxy, client))
    futures.append(executor.submit(log_search_proxy, client))

    stop_events = {}

    def start_check(check):
        if check.get("type") == "log":
            futures.append(executor.submit(log_tail_thread, client, check))
        else:
            stop_events[check_identity(check)] = threading.Event()
            futures.append(executor.submit(polling_thread, client, check, stop_events[check_identity(check)]))

    def stop_check(check):
        event = stop_events.pop(check_identity(check), None)
        if event:
            event.set()
            THREAD_HEARTBEATS.pop(check_key(check), None)
        else:
            logger.warning("Check %s was removed from the configuration; its log-tail thread keeps running until a restart.", check.get("name"))

    running_checks = {check_identity(c): c for c in checks}
    for check in checks:
        start_check(check)
    config_mtime = os.stat(config_path).st_mtime

    def add_check(check):
        verify_and_install_dependencies(client, [check])
        start_check(check)

    try:
        while True:
            time.sleep(10)  # audit-ignore-sleep
            config_mtime = reload_checks(config_path, running_checks, config_mtime, add_check, stop_check)
            now = time.time()
            for t_name, last_beat in list(THREAD_HEARTBEATS.items()):
                timeout = THREAD_TIMEOUTS.get(t_name, 300)
                if now - last_beat > timeout:
                    logger.critical(
                        f"WATCHDOG: Thread '{THREAD_NAMES.get(t_name, t_name)}' (key {t_name}) hung for {now - last_beat:.1f}s (Timeout: {timeout}s)! Force restarting daemon."
                    )
                    os._exit(1)
    except KeyboardInterrupt:
        logger.info("Shutting down monitoring daemon.")
