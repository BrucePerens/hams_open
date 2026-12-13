#!/usr/bin/env python3
# -*- coding: utf-8 -*-
# SPDX-License-Identifier: AGPL-3.0-or-later
"""
Distributed Cache Manager Daemon
--------------------------------
A standalone asynchronous Python daemon designed to enforce cache phase coherence.
It listens for PostgreSQL 'distributed_cache_invalidation' NOTIFY events and
pushes them to the central Redis pub/sub queue.
"""

import os
import asyncio
import logging
import json
import asyncpg
import redis.asyncio as redis
from dotenv import dotenv_values

logging.basicConfig(
    level=logging.INFO, format="%(asctime)s - %(levelname)s - %(message)s"
)
logger = logging.getLogger("cache_manager")

# --- Configuration ---
# [@ANCHOR: COMM_cache_manager_config]
# The daemon does not read /opt/hams/etc/keys/cache_manager.env (the Daemon Key Manager's Odoo login for
# this service): no line of it ever used ODOO_RPC_LOGIN or ODOO_RPC_KEY, and since it runs as its own
# account (hamsd_cache_manager) that odoo-owned 0600 file is unreadable to it, so opening it would stop
# the daemon at start.
#
# The restricted Postgres role's own file, written by provisioning (hams_shared infrastructure.py
# _provision_cache_manager_role, or scripts/provision_cache_manager_db_role.py) in the family key
# directory, odoo:hamsd_cache_manager 0640. Deliberately not the Daemon Key Manager's file, which
# key_registry._write_secure_env_file() rewrites with only ODOO_RPC_LOGIN/ODOO_RPC_KEY on every rotation.
DB_ENV_FILE = "/opt/hams/etc/keys/cache_manager/cache_manager_db.env"
# There is no fallback to the old flat keys/cache_manager_db.env (odoo:odoo 0600, deleted from hams1 on 2026-11-07): a missing
# DB_ENV_FILE leaves DB_USER/DB_PASS empty and _require_db_credentials() stops the daemon at start.


# The file's own DB_USER/DB_PASS always win over anything already exported (see below); its DB_HOST/DB_PORT/DB_NAME are only
# defaults, so a value the caller exported (a test run serving a per-slot database, hams_test_s3, from a file that names the
# host's hams_test) is kept. On a production host systemd loads the same file through EnvironmentFile=, so the two agree.
# [@ANCHOR: COMM_cache_manager_db_env_precedence]
def _apply_db_env_file(path, environ=None):
    environ = os.environ if environ is None else environ
    for name, value in dotenv_values(path).items():
        if value is None:
            continue
        # Credentials: the provisioned restricted-role values must override. If a systemd unit or container already
        # exports DB_USER/DB_PASS (e.g. a leftover/generic "odoo"/"odoo" from before this file existed), leaving
        # them would silently run the daemon unscoped with no indication anything was wrong, since the warning
        # below only checks whether this file EXISTS, not whether its values actually took effect.
        if name in ("DB_USER", "DB_PASS"):
            environ[name] = value
        else:
            environ.setdefault(name, value)


if os.path.exists(DB_ENV_FILE):
    _apply_db_env_file(DB_ENV_FILE)

DB_HOST = os.getenv("DB_HOST", "localhost")  # burn-ignore-env: cache-manager.service runs beside local postgresql.service (Requires=), and provision_cache_manager_db_role.py writes DB_HOST into its env file
DB_PORT = os.getenv("DB_PORT", "5432")
DB_NAME = os.getenv("DB_NAME", "odoo")
# This daemon only ever LISTENs on one Postgres channel and runs a
# constant-expression health check (`SELECT 1`) -- neither touches any
# table, so it needs no read/write privilege at all, only CONNECT on
# DB_NAME. No fallback password: a missing or misnamed DB_ENV_FILE (the
# systemd unit uses EnvironmentFile=-, which tolerates that) must stop the
# daemon, not quietly log in as the full-privilege "odoo" superuser role
# with a guessable literal password -- see _require_db_credentials().
# infrastructure.py's own provision_environment() provisions this
# role and writes DB_ENV_FILE automatically on every run (without that,
# nothing would call scripts/provision_cache_manager_db_role.py,
# so this file's own absence would be the normal case on every deployment,
# not an edge case); scripts/provision_cache_manager_db_role.py remains
# available for a remote/manually-administered Postgres host that
# infrastructure.py's own local-peer-auth provisioning can't reach.
DB_USER = os.getenv("DB_USER", "")
DB_PASS = os.getenv("DB_PASS", "")
if not os.path.exists(DB_ENV_FILE):
    logger.warning(
        "%s not found -- this daemon will refuse to start until it exists. "
        "Re-run infrastructure.py's own provisioning, or "
        "scripts/provision_cache_manager_db_role.py directly for a remote "
        "Postgres host, to create it.",
        DB_ENV_FILE,
    )


# [@ANCHOR: COMM_cache_manager_require_db_credentials]
# Verified by [@ANCHOR: test_main_refuses_to_start_without_a_database_password]
def _require_db_credentials():
    if not DB_USER or not DB_PASS:
        raise RuntimeError(
            "DB_USER and DB_PASS must both be set -- refusing to connect to "
            "PostgreSQL without real, scoped credentials. Run "
            "scripts/provision_cache_manager_db_role.py (or infrastructure.py's "
            "own provisioning) for this deployment first."
        )

# Use PGHOST if provided (e.g. for pgsock in VM)
if os.getenv("PGHOST"):
    DB_HOST = os.getenv("PGHOST")

REDIS_HOST = os.getenv("REDIS_HOST", os.getenv("redis_host", "localhost"))  # burn-ignore-env: cache-manager.service runs beside local redis-server.service (Requires=); containers set REDIS_HOST
REDIS_PORT = int(os.getenv("REDIS_PORT", os.getenv("redis_port", "6379")))
REDIS_PASS = os.getenv("REDIS_PASSWORD", os.getenv("redis_password"))
# The production ACL user (redis.env); unset on a test box, where Redis needs no AUTH.
REDIS_USERNAME = os.getenv("REDIS_USERNAME") or None

PG_CHANNEL = "distributed_cache_invalidation"
REDIS_CHANNEL = "odoo_cache_invalidation_bus"

redis_client = None
# Invalidations Redis has not taken yet (it was unreachable); _loop_step() retries them. One entry per model.
_pending_invalidations = set()


async def broadcast_to_redis(payload):
    # [@ANCHOR: COMM_cache_manager_redis_publish]
    """
    Deletes the model's Redis keys, then pushes the invalidation payload to the central Redis bus
    for all active Odoo WSGI workers to intercept.

    The writing worker deletes the keys itself after commit, but that delete is lost when Redis is unreachable
    then (or the worker dies first), and the stale entries would refill every L1 cache for up to 24 hours. So the
    delete is repeated here, and a payload Redis did not take is kept and retried.
    """
    if not redis_client:
        return
    try:
        # Security: Validate JSON payload before publishing to Redis bus
        data = json.loads(payload)
        if not isinstance(data, dict) or not data.get("model") or not data.get("dbname"):
            logger.warning("Invalid payload received from Postgres: %s", payload)
            return

        # Delete before the counter bump: a worker flushes its L1 on the bump and must not refill from a stale key.
        keys = []
        async for key in redis_client.scan_iter(match=f"{data['dbname']}:distributed_cache:{data['model']}:*", count=1000):
            keys.append(key)
            if len(keys) >= 1000:
                await redis_client.delete(*keys)
                keys = []
        if keys:
            await redis_client.delete(*keys)

        async with redis_client.pipeline() as pipe:
            pipe.publish(REDIS_CHANNEL, payload)
            pipe.incr("global_cache_invalidation_counter")
            await pipe.execute()
        _pending_invalidations.discard(payload)
        # SYSTEM OVERRIDE: Published invalidation to Redis: %s
        logger.info("Published invalidation to Redis: %s", payload)
    except json.JSONDecodeError:
        logger.error("Malformed JSON payload from Postgres: %s", payload)
    except redis.RedisError as e:
        _pending_invalidations.add(payload)
        logger.warning("Redis invalidation failed, will retry: %s: %s", payload, e)
    except Exception as e:  # audit-ignore-catch-all: # Tested by [@ANCHOR: COMM_test_cache_manager_exception_handling]
        logger.exception("Redis publish failed: %s", e)


# [@ANCHOR: distributed_redis_cache:COMM_cache_manager_bump_counter_on_connect]
async def _bump_invalidation_counter():
    """NOTIFYs sent while this daemon was not listening (a daemon restart, a dropped Postgres connection) were never
    published, so no worker knows its L1 cache may hold stale entries. Bumping the shared counter makes every worker
    flush its L1 on its next poll."""
    try:
        await redis_client.incr("global_cache_invalidation_counter")
    except redis.RedisError as e:
        logger.warning("Could not bump the cache invalidation counter after connecting: %s", e)


HEALTH_CHECK_SECONDS = 60
RECONNECT_RETRY_SECONDS = 5


# [@ANCHOR: distributed_redis_cache:COMM_cache_manager_loop_step]
async def _loop_step(db_conns, reconnect):
    """One pass of the main loop: connect if there is no connection, else health-check each one. Returns the seconds to
    sleep before the next pass: a failed connect is retried after RECONNECT_RETRY_SECONDS, not the health-check
    period. ``reconnect`` is an async callable returning True when it connected.

    Each pass first retries the invalidations Redis did not take."""
    for payload in list(_pending_invalidations):
        await broadcast_to_redis(payload)
    if not db_conns and not await reconnect():
        return RECONNECT_RETRY_SECONDS
    # execute() needs a timeout: connect()'s own timeout only bounds the handshake, and a blackholed session would
    # otherwise block here forever instead of reaching the reconnect path.
    for conn in list(db_conns):
        if conn.is_closed():
            if not await reconnect():
                return RECONNECT_RETRY_SECONDS
            break
        await conn.execute("SELECT 1", timeout=10)
    return HEALTH_CHECK_SECONDS


_background_tasks = set()

# [@ANCHOR: distributed_redis_cache:COMM_postgres_notify_handler]
def postgres_notify_handler(connection, pid, channel, payload):
    """
    Synchronous callback fired by asyncpg when a NOTIFY arrives.
    Schedules the Redis broadcast task on the asyncio event loop.
    """
    logger.info("Received Postgres NOTIFY on %s: %s", channel, payload)
    task = asyncio.create_task(broadcast_to_redis(payload))
    _background_tasks.add(task)
    task.add_done_callback(_background_tasks.discard)


# [@ANCHOR: distributed_redis_cache:cache_manager_main]
async def main():
    global redis_client
    logger.info("Initializing Distributed Cache Manager Daemon...")
    _require_db_credentials()

    # 1. Connect to Redis
    #
    # socket_timeout/socket_connect_timeout are required: this client is
    # created once and never re-verified after the initial ping() -- if Redis becomes
    # unresponsive later (CPU-pegged, a blocking command from another
    # client, a partial network partition), pipe.execute() in
    # broadcast_to_redis() below could hang indefinitely. Since
    # postgres_notify_handler() spawns a brand-new task per NOTIFY
    # regardless of whether earlier ones finished, a sustained Redis stall
    # would grow _background_tasks (and its open sockets/coroutine frames)
    # without bound for as long as the stall lasted, while silently
    # dropping every invalidation during that window. A real socket
    # timeout means a stalled Redis surfaces as a real, per-call failure
    # (caught by broadcast_to_redis()'s own except block) instead of an
    # unbounded hang.
    try:
        redis_client = redis.Redis(
            host=REDIS_HOST,
            port=REDIS_PORT,
            db=0,
            username=REDIS_USERNAME,
            password=REDIS_PASS,
            decode_responses=True,
            socket_timeout=10,
            socket_connect_timeout=10,
        )
        await redis_client.ping()
        logger.info("Connected to Redis at %s:%s", REDIS_HOST, REDIS_PORT)
    except redis.RedisError as e:
        logger.critical("Fatal Redis connection error: %s", e)
        return

    # 2. Connect to PostgreSQL and LISTEN
    db_conns = []
    
    async def _reconnect():
        # This daemon serves exactly one Odoo database -- both its own
        # README ("Listens for ... NOTIFY events from the Odoo PostgreSQL
        # database", singular) and docs/journeys/daemon_operations.md
        # ("maintain a non-blocking LISTEN state on the database", also
        # singular, driven by the DB_NAME config value) document a
        # single-database daemon. It used to instead enumerate and hold a
        # permanent LISTEN connection open on EVERY non-template database
        # on the whole Postgres cluster -- a real, previously undiscovered
        # bug, not intentional multi-tenant support: this codebase's own
        # actual tenancy model (see ses_webhook's privilege-boundary work)
        # is many res.company records inside ONE database, not one
        # database per tenant. Confirmed as the real cause of
        # test_real_cache_manager_redis's intermittent failure: this
        # sandbox alone had accumulated 99 leftover test databases from
        # unrelated `test.py -d <name>` runs, and one persistent
        # connection per database very nearly exhausted Postgres's entire
        # max_connections budget by itself.
        nonlocal db_conns
        for conn in db_conns:
            if not conn.is_closed():
                await conn.close()
        db_conns.clear()

        try:
            conn = await asyncpg.connect(
                host=DB_HOST, port=DB_PORT, user=DB_USER, password=DB_PASS, database=DB_NAME, timeout=10
            )
            await conn.add_listener(PG_CHANNEL, postgres_notify_handler)
            db_conns.append(conn)
            await _bump_invalidation_counter()
            logger.info("Listening to PostgreSQL channel '%s' on database '%s'...", PG_CHANNEL, DB_NAME)
            return True
        except Exception as e:  # audit-ignore-catch-all: # Tested by [@ANCHOR: COMM_test_cache_manager_exception_handling]
            # A daemon that can never reach Postgres in the first place
            # (a real, realistic startup-ordering condition) must not crash.
            # # Verified by [@ANCHOR: COMM_test_cache_manager_reconnect_failure]
            logger.exception("Could not connect to database %s: %s", DB_NAME, e)
            return False

    while True:
        try:
            delay = await _loop_step(db_conns, _reconnect)
            await asyncio.sleep(delay)  # audit-ignore-sleep: # Tested by [@ANCHOR: COMM_test_cache_manager_sleep]
        except asyncio.CancelledError:
            logger.info("Daemon shutting down cleanly.")
            break
        except Exception as e:  # audit-ignore-catch-all: # Tested by [@ANCHOR: COMM_test_cache_manager_exception_handling]
            logger.exception("PostgreSQL connection error: %s. Reconnecting in 5s...", e)
            try:
                await asyncio.sleep(5)  # audit-ignore-sleep: # Tested by [@ANCHOR: COMM_test_cache_manager_sleep]
                for conn in db_conns:
                    if not conn.is_closed():
                        await conn.close()
                db_conns.clear()
            except asyncio.CancelledError:
                break

    if redis_client:
        await redis_client.aclose()
    for conn in db_conns:
        if not conn.is_closed():
            await conn.close()


if __name__ == "__main__":
    try:
        asyncio.run(main())
    except KeyboardInterrupt:
        logger.info("Daemon manually terminated.")
