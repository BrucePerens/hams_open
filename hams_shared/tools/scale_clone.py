#!/usr/bin/env python3
# Copyright © Bruce Perens K6BP. AGPL-3.0.
"""The scale stage on a copy of a real database: neutralized first, served with no route off this machine, dropped after.

`run` copies --source on a PRIVATE PostgreSQL instance (its unix socket is --socket), neutralizes the copy, serves it in
a new network namespace that holds only loopback, and times the pages of the repositories' scale plans. It refuses when
the namespace has any other interface or a route. The data is real people's: it prints counts and timings only, and its
logs stay in a mode-700 directory under --root that is removed with the copy. `prune` deletes dated clone directories
older than --days. See tools/README.md, "Scale stage".
"""
import argparse
import datetime
import os
import re
import secrets
import shutil
import subprocess
import sys
import time

import psycopg2
from psycopg2 import sql

import scale_stage

ROOT = "/storage/agent_work/hams_clone"
SECRET_NAMES = r"(secret|token|passw|api_?key|private_key|webhook|credential|_pass$|p256dh)"
ADMIN_UID = 2


def isolation_problems(net_dev="/proc/net/dev", routes="/proc/net/route"):
    """Why this process could still reach another machine; empty inside a namespace with loopback alone."""
    with open(net_dev) as handle:
        interfaces = [line.split(":")[0].strip() for line in handle.read().splitlines()[2:]]
    with open(routes) as handle:
        routed = [line.split()[0] for line in handle.read().splitlines()[1:] if line.split()]
    problems = ["network interface %s" % name for name in interfaces if name != "lo"]
    return problems + ["a route through %s" % name for name in routed if name != "lo"]


def secret_columns(cursor):
    """[(table, column, data type, nullable)] of every text or binary column that names a secret."""
    cursor.execute(
        "SELECT c.table_name, c.column_name, c.data_type, c.is_nullable = 'YES' FROM information_schema.columns c "
        "JOIN information_schema.tables t USING (table_schema, table_name) "
        "WHERE c.table_schema = 'public' AND t.table_type = 'BASE TABLE' AND c.column_name ~* %s "
        "AND c.data_type IN ('character varying', 'text', 'bytea') "
        "AND (c.table_name, c.column_name) <> ('res_users', 'password') "
        "ORDER BY 1, 2",
        (SECRET_NAMES,),
    )
    return cursor.fetchall()


def has_table(cursor, table):
    cursor.execute("SELECT to_regclass(%s) IS NOT NULL", ("public." + table,))
    return cursor.fetchone()[0]


def neutralize(connection, say=print):
    """One transaction that leaves nothing able to send, fetch, pay or sign in. Returns the administrator's (login, password).

    No daemon is started against the copy, so no external synchronization runs. Any failing statement rolls back all of
    it and raises.
    """
    statements = [
        ("ir_cron", "UPDATE ir_cron SET active = FALSE"),
        ("ir_mail_server", "UPDATE ir_mail_server SET active = FALSE, smtp_host = 'invalid.invalid', smtp_user = NULL, "
                           "smtp_pass = NULL"),
        ("fetchmail_server", "UPDATE fetchmail_server SET active = FALSE, server = 'invalid.invalid', \"user\" = NULL, "
                             "password = NULL"),
        ("mail_mail", "DELETE FROM mail_mail"),
        ("res_users_apikeys", "DELETE FROM res_users_apikeys"),
        ("payment_provider", "UPDATE payment_provider SET state = 'disabled'"),
        ("ir_config_parameter", "DELETE FROM ir_config_parameter WHERE key ~* '%s' AND key <> 'database.secret'" % SECRET_NAMES),
    ]
    with connection, connection.cursor() as cursor:
        for table, statement in statements:
            if has_table(cursor, table):
                cursor.execute(statement)
                say("[*] neutralize: %s: %d rows" % (table, cursor.rowcount))
        cursor.execute("UPDATE ir_config_parameter SET value = %s WHERE key = 'database.secret'", (secrets.token_hex(32),))
        for table, column, kind, nullable in secret_columns(cursor):
            if kind == "bytea":
                value = sql.SQL("NULL" if nullable else "''::bytea")
            else:
                value = sql.SQL("md5(random()::text || ctid::text)")
            cursor.execute(sql.SQL("UPDATE {t} SET {c} = {v} WHERE {c} IS NOT NULL").format(
                t=sql.Identifier(table), c=sql.Identifier(column), v=value))
            if cursor.rowcount:
                say("[*] neutralize: %s.%s: %d rows" % (table, column, cursor.rowcount))
        password = secrets.token_urlsafe(24)
        cursor.execute("UPDATE res_users SET password = NULL")
        cursor.execute("UPDATE res_users SET password = %s WHERE id = %s RETURNING login", (password, ADMIN_UID))
        login = cursor.fetchone()[0]
    return login, password


def neutralized_problems(cursor):
    """What neutralize() should have left empty and did not."""
    checks = [
        ("ir_cron", "active crons", "SELECT count(*) FROM ir_cron WHERE active"),
        ("ir_mail_server", "outgoing mail servers", "SELECT count(*) FROM ir_mail_server WHERE active "
                                                    "AND smtp_host <> 'invalid.invalid'"),
        ("fetchmail_server", "incoming mail servers", "SELECT count(*) FROM fetchmail_server WHERE active"),
    ]
    problems = []
    for table, what, query in checks:
        if has_table(cursor, table):
            cursor.execute(query)
            count = cursor.fetchone()[0]
            if count:
                problems.append("%d %s" % (count, what))
    return problems


def mark_administrator_verified(db):
    """On the copy: the signed-in pages are for verified members, which a production administrator may not be."""
    connection = psycopg2.connect(dbname=db)
    with connection, connection.cursor() as cursor:
        if "verified_licensed_radio_amateur" in scale_stage.table_columns(cursor, "res_users"):
            cursor.execute("UPDATE res_users SET verified_licensed_radio_amateur = TRUE WHERE id = %s", (ADMIN_UID,))
    connection.close()


def make_neutral(args, log):
    """Odoo's own neutralize (every installed module's data/neutralize.sql), ours, and the check of both.
    Returns the administrator's (login, password)."""
    subprocess.run(["/usr/bin/odoo", "neutralize", "-d", args.copy, *database_arguments(args)],
                   check=True, stdout=log, stderr=subprocess.STDOUT)
    connection = psycopg2.connect(dbname=args.copy)
    try:
        login, password = neutralize(connection)
        with connection, connection.cursor() as cursor:
            left = neutralized_problems(cursor)
    finally:
        connection.close()
    if left:
        raise SystemExit("REFUSING: still not neutral: " + ", ".join(left))
    return login, password


def database_arguments(args):
    return ["--db_host", args.socket, "--db_user", args.db_user, "--addons-path", args.addons_path,
            "--data-dir", os.path.join(args.root, "work", args.copy, "data")]


def upgrade(args, log):
    """`-u args.update` on the copy, so code newer than the data can serve it. An upgrade may turn crons back on:
    neutralize after it."""
    start = time.monotonic()
    subprocess.run(["/usr/bin/odoo", "-d", args.copy, *database_arguments(args), "-u", args.update, "--stop-after-init",
                    "--workers=0", "--max-cron-threads=0", "--no-http"], check=True, stdout=log, stderr=subprocess.STDOUT)
    print("[*] clone: upgrade of %s took %.0f s" % (args.update, time.monotonic() - start))


def prune(root, days, today=None, say=print):
    """Delete `root`'s YYYY-MM-DD directories older than `days`, but never one whose PostgreSQL is running."""
    today = today or datetime.date.today()
    removed = []
    for name in sorted(os.listdir(root)):
        if not re.fullmatch(r"\d{4}-\d\d-\d\d", name):
            continue
        path = os.path.join(root, name)
        if (today - datetime.date.fromisoformat(name)).days <= days:
            continue
        if os.path.exists(os.path.join(path, "pgdata", "postmaster.pid")):
            say("[!] prune: %s: its PostgreSQL has a postmaster.pid, kept" % name)
            continue
        shutil.rmtree(path)
        removed.append(name)
        say("[*] prune: removed %s" % name)
    return removed


def inside(args):
    """The part that runs in the empty network namespace."""
    problems = isolation_problems()
    if problems:
        raise SystemExit("REFUSING: not isolated: " + ", ".join(problems))
    os.umask(0o077)
    work = os.path.join(args.root, "work", args.copy)
    os.makedirs(work, mode=0o700)
    os.environ.update(PGHOST=args.socket, PGUSER=args.superuser, HOME=work, XDG_DATA_HOME=work,
                      REDIS_URL="redis://localhost:6379/0")
    for name in ("PGPASSWORD", "REDIS_USERNAME", "REDIS_PASSWORD"):
        os.environ.pop(name, None)
    redis = subprocess.Popen(["redis-server", "--bind", "127.0.0.1", "--port", "6379", "--save", "", "--dir", work],
                             stdout=subprocess.DEVNULL)
    maintenance = psycopg2.connect(dbname="postgres")
    maintenance.autocommit = True
    try:
        with maintenance.cursor() as cursor:
            names = sql.Identifier(args.copy), sql.Identifier(args.source)
            create = sql.SQL("CREATE DATABASE {} TEMPLATE {} OWNER {}")
            cursor.execute(create.format(*names, sql.Identifier(args.db_user)))
        with open(os.path.join(work, "neutralize.log"), "w") as log:
            login, password = make_neutral(args, log)
        if args.update:
            with open(os.path.join(work, "upgrade.log"), "w") as log:
                upgrade(args, log)
                login, password = make_neutral(args, log)
        log_path = os.path.join(work, "odoo.log")
        extra = database_arguments(args)
        pages = [page for plan in scale_stage.load_plans(args.addons_path) for page in plan.PAGES]
        mark_administrator_verified(args.copy)
        with scale_stage.Server(args.addons_path, args.copy, log_path, extra) as server:
            sample = scale_stage.sample_callsign("dbname=" + args.copy)
            problems = scale_stage.time_pages(server, args.copy, pages, password, login=login, callsign=sample)
        with open(log_path, encoding="utf-8", errors="replace") as log:
            slow = scale_stage.slow_statements(log.read())
        print("[*] clone: %d slow statements (text in %s with --keep)" % (len(slow), log_path))
        for problem in problems:
            print("❌ clone: %s" % problem)
        return 1 if problems else 0
    finally:
        if not args.keep:
            with maintenance.cursor() as cursor:
                cursor.execute(sql.SQL("DROP DATABASE IF EXISTS {} WITH (FORCE)").format(sql.Identifier(args.copy)))
            shutil.rmtree(work, ignore_errors=True)
        maintenance.close()
        redis.terminate()
        redis.wait()


def isolated_command(args_list):
    """`args_list` of this script, as this user, in a new network namespace whose loopback is up."""
    shell = ('ip link set lo up || exit 1; u=$1; g=$2; shift 2; '
             'exec setpriv --reuid="$u" --regid="$g" --init-groups -- "$@"')
    return ["sudo", "unshare", "--net", "--", "sh", "-c", shell, "sh", str(os.getuid()), str(os.getgid()),
            sys.executable, os.path.abspath(__file__)] + args_list


def build_parser():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    commands = parser.add_subparsers(dest="command", required=True)
    run = commands.add_parser("run")
    run.add_argument("--socket", default=os.path.join(ROOT, "s"), help="unix socket directory of the private PostgreSQL")
    run.add_argument("--source", default="hams_prod")
    run.add_argument("--superuser", default="postgres", help="role that copies and neutralizes")
    run.add_argument("--db-user", default="odoo", help="role Odoo connects as, production's own")
    run.add_argument("--copy", default="scale_clone_copy")
    run.add_argument("--addons-path", required=True)
    run.add_argument("--update", help="modules to upgrade on the copy while the server starts (\"all\")")
    run.add_argument("--keep", action="store_true", help="keep the copy and its logs")
    run.add_argument("--root", default=ROOT)
    run.add_argument("--inside", action="store_true", help=argparse.SUPPRESS)
    prune_parser = commands.add_parser("prune")
    prune_parser.add_argument("--days", type=int, default=7)
    prune_parser.add_argument("--root", default=ROOT)
    return parser


def main(argv=None):
    argv = sys.argv[1:] if argv is None else argv
    args = build_parser().parse_args(argv)
    if args.command == "prune":
        prune(args.root, args.days)
        return 0
    if args.copy == args.source:
        raise SystemExit("REFUSING: --copy must not be --source")
    if args.inside:
        return inside(args)
    return subprocess.run(isolated_command(argv + ["--inside"])).returncode


if __name__ == "__main__":
    sys.exit(main())
