#!/usr/bin/env python3
# Copyright © Bruce Perens K6BP. AGPL-3.0.
"""test.py --scale: fill the database the tests installed with production-sized synthetic rows, then time pages on it.

Synthetic data only. Each addons repository may ship `devbox_tools/scale_plan.py`, which says what to make (see load_plans()).
The database is first moved to the tablespace `hams_scale`, on a large disk, made once by `scale_stage.py setup`.
A page whose 95th percentile is over the target, or that does not answer 200, fails the stage; statements slower than
HAMS_SLOW_SQL_MS are listed. See tools/README.md, "Scale stage".
"""
import argparse
import collections
import http.client
import importlib.util
import math
import os
import re
import signal
import subprocess
import sys
import time
import urllib.error
import urllib.request

import psycopg2
from psycopg2 import sql

import prefork_stage

TABLESPACE = "hams_scale"
DEFAULT_DIRECTORY = "/storage/pg_scale_tablespace"
P95_TARGET = 0.3
REQUESTS = 20
BATCH = 500000
PLAN_PATH = os.path.join("devbox_tools", "scale_plan.py")
ADMIN_PASSWORD = "admin"


def load_plans(addons_path):
    """The `scale_plan` modules of the repositories on the addons path, each once, in path order.

    A plan has TABLES, a list of Table; PAGES, a list of Page; and may have seed(client), which creates through the
    ORM the one template record that a Table clones, so required fields and defaults are the model's own.
    """
    plans, seen = [], set()
    for directory in addons_path.split(","):
        for root in (directory, os.path.dirname(directory.rstrip("/"))):
            path = os.path.realpath(os.path.join(root, PLAN_PATH))
            if path not in seen and os.path.isfile(path):
                seen.add(path)
                spec = importlib.util.spec_from_file_location("scale_plan_%d" % len(seen), path)
                module = importlib.util.module_from_spec(spec)
                spec.loader.exec_module(module)
                plans.append(module)
    return plans


# [@ANCHOR: scale_stage:Table]
class Table:
    """`rows` rows of `table`, cloned from its template row (`template` is a WHERE clause).

    `columns` maps a column to an SQL expression of `g` (1..rows) and `s` (the template row); every other column but
    `id` is copied. `basis` says where the row count comes from. A table that is absent (module not installed) is
    skipped.
    """

    def __init__(self, table, rows, columns, basis, template="TRUE"):
        self.table, self.rows, self.columns, self.basis, self.template = table, rows, columns, basis, template


# [@ANCHOR: scale_stage:Page]
class Page:
    """A path to GET. `user` is "" for anonymous or "admin" for a signed-in request. `requests` is for rate-limited pages."""

    def __init__(self, name, path, user="", requests=REQUESTS):
        self.name, self.path, self.user, self.requests = name, path, user, requests


def table_columns(cursor, table):
    """The writable columns of `table` but `id`; empty when the table is absent."""
    cursor.execute(
        "SELECT column_name FROM information_schema.columns WHERE table_schema = 'public' AND table_name = %s "
        "AND column_name <> 'id' AND is_generated = 'NEVER' ORDER BY ordinal_position",
        (table,),
    )
    return [row[0] for row in cursor.fetchall()]


def clone_statement(cursor, plan):
    """The INSERT for one batch of `plan`, taking (template id, first g, last g); None when the table is absent."""
    columns = table_columns(cursor, plan.table)
    if not columns:
        return None
    unknown = set(plan.columns) - set(columns)
    if unknown:
        raise RuntimeError("%s: the plan names columns the schema no longer has: %s" % (plan.table, sorted(unknown)))
    values = [sql.SQL(plan.columns[c].replace("%", "%%")) if c in plan.columns else sql.Identifier("s", c) for c in columns]
    return sql.SQL(
        "INSERT INTO {table} ({columns}) SELECT {values} FROM (SELECT * FROM {table} WHERE id = %s) s, "
        "generate_series(%s::bigint, %s::bigint) g"
    ).format(
        table=sql.Identifier(plan.table),
        columns=sql.SQL(", ").join(map(sql.Identifier, columns)),
        values=sql.SQL(", ").join(values),
    )


def drop_secondary_indexes(cursor, table):
    """Drop `table`'s indexes that enforce nothing and return the statements that make them again. Keeping twenty of
    them up to date row by row made a ten-million-row load take hours."""
    cursor.execute(
        "SELECT indexrelid::regclass::text, pg_get_indexdef(indexrelid) FROM pg_index "
        "WHERE indrelid = %s::regclass AND NOT indisunique AND NOT indisprimary",
        ('public."%s"' % table,),
    )
    found = cursor.fetchall()
    for name, _definition in found:
        cursor.execute("DROP INDEX " + name)
    return [definition for _name, definition in found]


def load_table(connection, plan, factor, say=print):
    """Load one Table; returns the number of rows inserted."""
    rows = max(1, int(plan.rows * factor))
    with connection, connection.cursor() as cursor:
        statement = clone_statement(cursor, plan)
        if statement is None:
            say("[*] scale: %s: not installed, skipped" % plan.table)
            return 0
        cursor.execute(
            sql.SQL("SELECT id FROM {} WHERE {} ORDER BY id LIMIT 1").format(sql.Identifier(plan.table), sql.SQL(plan.template))
        )
        template = cursor.fetchone()
    if not template:
        raise RuntimeError("%s: no template row where %s" % (plan.table, plan.template))
    start = time.monotonic()
    with connection, connection.cursor() as cursor:
        cursor.execute("SET synchronous_commit = off; SET maintenance_work_mem = '1GB'")
        indexes = drop_secondary_indexes(cursor, plan.table) if rows >= BATCH else []
    for first in range(1, rows + 1, BATCH):
        with connection, connection.cursor() as cursor:
            cursor.execute(statement, (template[0], first, min(rows, first + BATCH - 1)))
    for definition in indexes:
        with connection, connection.cursor() as cursor:
            cursor.execute(definition.replace("%", "%%"))
    say("[*] scale: %s: %d rows in %.0f s (%s)" % (plan.table, rows, time.monotonic() - start, plan.basis))
    return rows


def p95(times):
    ordered = sorted(times)
    return ordered[max(0, math.ceil(0.95 * len(ordered)) - 1)]


# [@ANCHOR: scale_stage:NoRedirect]
class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        return None


def time_page(base_url, page, cookie):
    """(status, [seconds]) of the page's GETs after one warm-up. A redirect is its own status, not followed."""
    opener = urllib.request.build_opener(NoRedirect)
    headers = {"Cookie": cookie} if cookie else {}
    status, times = 200, []
    for attempt in range(page.requests + 1):
        start = time.monotonic()
        try:
            with opener.open(urllib.request.Request(base_url + page.path, headers=headers), timeout=250) as reply:
                reply.read()
                status = reply.status
        except urllib.error.HTTPError as e:
            status = e.code
        except (OSError, http.client.HTTPException) as e:
            return type(e).__name__, [time.monotonic() - start]
        if attempt:
            times.append(time.monotonic() - start)
        if status != 200:
            return status, times or [time.monotonic() - start]
    return status, times


def slow_statements(text):
    """[(count, worst ms, statement)] of the SLOWSQL lines, worst first."""
    worst, count = {}, collections.Counter()
    for milliseconds, statement in re.findall(r"SLOWSQL (\d+) ms (.*)", text):
        count[statement] += 1
        worst[statement] = max(worst.get(statement, 0), int(milliseconds))
    return sorted(((count[s], worst[s], s) for s in worst), key=lambda row: -row[1])


# [@ANCHOR: scale_stage:Server]
class Server:
    """Odoo's prefork server with production's limits (prefork_stage.py) on `db`, logging slow statements."""

    def __init__(self, addons_path, db, log_path, extra=()):
        self.port, gevent_port = prefork_stage.free_port(), prefork_stage.free_port()
        launcher = os.path.join(os.path.dirname(os.path.abspath(__file__)), "scale_odoo.py")
        self.command = prefork_stage.server_command(launcher, addons_path, db, self.port, gevent_port) + list(extra)
        self.log_path = log_path
        self.url = "http://127.0.0.1:%d" % self.port

    def __enter__(self):
        with open(self.log_path, "wb") as log:
            self.process = subprocess.Popen(self.command, stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
        try:
            prefork_stage.wait_for("HTTP worker", lambda: prefork_stage.Client(self.url).request("/web/health"), 600)
        except BaseException:
            self.__exit__()
            raise
        return self

    def __exit__(self, *exc):
        self.process.send_signal(signal.SIGINT)
        try:
            self.process.wait(timeout=90)
        except subprocess.TimeoutExpired:
            os.killpg(self.process.pid, signal.SIGKILL)  # our own session, started above
            self.process.wait()


def sample_callsign(dsn):
    """One callsign of the database's callbook, for a record page's "{callsign}". Never printed."""
    connection = psycopg2.connect(dsn)
    with connection, connection.cursor() as cursor:
        found = None
        if table_columns(cursor, "ham_callbook"):
            cursor.execute("SELECT upper(callsign) FROM ham_callbook WHERE callsign ~ '^[A-Za-z0-9]+$' ORDER BY id LIMIT 1")
            found = cursor.fetchone()
    connection.close()
    return found[0] if found else "NONE"


def time_pages(server, db, pages, password, say=print, login="admin", callsign="NONE"):
    """Time each page; returns the problems. Prints one line per page: name, status, p95."""
    client = prefork_stage.Client(server.url)
    client.request("/web/session/authenticate", {"db": db, "login": login, "password": password})
    problems = []
    for page in pages:
        target = Page(page.name, page.path.replace("{callsign}", callsign), page.user, page.requests)
        status, times = time_page(server.url, target, client.cookie if page.user else None)
        worst = p95(times)
        say("[*] scale: %-32s status %s p95 %.3f s" % (page.name, status, worst))
        if status != 200:
            problems.append("%s: answered %s" % (page.name, status))
        elif worst > P95_TARGET:
            problems.append("%s: p95 %.3f s is over %.1f s" % (page.name, worst, P95_TARGET))
    return problems


def move_to_tablespace(db, maintenance_dsn="dbname=postgres"):
    connection = psycopg2.connect(maintenance_dsn)
    connection.autocommit = True
    try:
        with connection.cursor() as cursor:
            cursor.execute("SELECT 1 FROM pg_tablespace WHERE spcname = %s", (TABLESPACE,))
            if not cursor.fetchone():
                raise RuntimeError("no tablespace %s: run `scale_stage.py setup` once on this machine" % TABLESPACE)
            name = sql.Identifier(db)
            cursor.execute(sql.SQL("ALTER DATABASE {} SET TABLESPACE {}").format(name, sql.Identifier(TABLESPACE)))
            cursor.execute(sql.SQL("ALTER DATABASE {} SET temp_tablespaces = {}").format(name, sql.Identifier(TABLESPACE)))
    finally:
        connection.close()


def run(addons_path, db, log_path, factor=1.0, say=print):
    """The whole stage on an installed test database; returns the problems, empty when it passes."""
    plans = load_plans(addons_path)
    if not plans:
        return ["no %s in any repository on the addons path" % PLAN_PATH]
    move_to_tablespace(db)
    with Server(addons_path, db, log_path + ".seed") as server:
        client = prefork_stage.Client(server.url)
        client.request("/web/session/authenticate", {"db": db, "login": "admin", "password": ADMIN_PASSWORD})
        for plan in plans:
            if hasattr(plan, "seed"):
                plan.seed(client)
    connection = psycopg2.connect(dbname=db)
    try:
        for plan in plans:
            for table in plan.TABLES:
                load_table(connection, table, factor, say)
        connection.autocommit = True
        with connection.cursor() as cursor:
            cursor.execute("ANALYZE")
            cursor.execute("SELECT pg_size_pretty(pg_database_size(current_database()))")
            say("[*] scale: database size %s" % cursor.fetchone()[0])
    finally:
        connection.close()
    with Server(addons_path, db, log_path) as server:
        pages = [page for plan in plans for page in plan.PAGES]
        problems = time_pages(server, db, pages, ADMIN_PASSWORD, say, callsign=sample_callsign("dbname=" + db))
    with open(log_path, encoding="utf-8", errors="replace") as log:
        for count, worst, statement in slow_statements(log.read())[:20]:
            say("[*] scale: slow statement, %d times, worst %d ms: %s" % (count, worst, statement))
    return problems


def setup(directory, say=print):
    """Once per machine, as a user with sudo: the directory and the tablespace. Idempotent."""
    psql = ["sudo", "-u", "postgres", "psql", "-v", "ON_ERROR_STOP=1", "-Atq", "-d", "postgres", "-c"]
    have = subprocess.run(
        psql + ["SELECT pg_tablespace_location(oid) FROM pg_tablespace WHERE spcname = '%s'" % TABLESPACE],
        check=True, capture_output=True, text=True,
    ).stdout.strip()
    if have:
        say("tablespace %s is at %s" % (TABLESPACE, have))
        return
    if not re.fullmatch(r"(/[A-Za-z0-9_.-]+)+", directory):
        raise SystemExit("not a plain absolute path: %r" % directory)
    subprocess.run(["sudo", "install", "-d", "-o", "postgres", "-g", "postgres", "-m", "700", directory], check=True)
    subprocess.run(psql + ["CREATE TABLESPACE %s LOCATION '%s'" % (TABLESPACE, directory)], check=True)
    say("tablespace %s created at %s" % (TABLESPACE, directory))


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("command", choices=["setup"])
    parser.add_argument("--directory", default=DEFAULT_DIRECTORY)
    args = parser.parse_args(argv)
    setup(args.directory)
    return 0


if __name__ == "__main__":
    sys.exit(main())
