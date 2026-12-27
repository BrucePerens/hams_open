#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# -*- coding: utf-8 -*-

import fnmatch
import os
import sys
import tempfile
import unittest
import unittest.mock
from unittest.mock import patch, AsyncMock

# Bridge the local directory to import the daemon module for testing,
# matching daemons/dx_firehose/test_dx_firehose.py's own convention.
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import cache_manager  # noqa: E402


class RequireDbCredentialsTests(unittest.IsolatedAsyncioTestCase):
    """Tests [@ANCHOR: COMM_cache_manager_require_db_credentials]

    DB_USER/DB_PASS must not default to the literal "odoo"/"odoo" whenever DB_ENV_FILE is
    absent (the normal case on a deployment where infrastructure.py's own provisioning has not
    written it; see infrastructure.py's _provision_cache_manager_role). An unset DB_USER/DB_PASS
    pair must now
    stop main() before it ever reaches Redis or PostgreSQL, not silently connect as a
    full-privilege role with a guessable literal password.
    """

    def test_refuses_to_start_without_both_credentials(self):
        for user, password in (("cache_manager_ro", ""), ("", "real-password"), ("", "")):
            with self.subTest(user=user, password=password), \
                 patch.object(cache_manager, "DB_USER", user), \
                 patch.object(cache_manager, "DB_PASS", password):
                with self.assertRaises(RuntimeError):
                    cache_manager._require_db_credentials()

    def test_does_not_raise_when_both_credentials_are_present(self):
        with patch.object(cache_manager, "DB_USER", "cache_manager_ro"), \
             patch.object(cache_manager, "DB_PASS", "real-password"):
            cache_manager._require_db_credentials()  # must not raise

    async def test_main_refuses_to_start_without_a_database_password(self):
        # Tests [@ANCHOR: COMM_cache_manager_require_db_credentials]
        # Tests [@ANCHOR: distributed_redis_cache:cache_manager_main]
        # Proves the guard is actually wired into main(), not just defined
        # and never called -- main() must raise before it ever touches
        # Redis (create_redis_client below would otherwise be a real
        # connection attempt against whatever REDIS_HOST happens to
        # resolve to in this test environment).
        create_redis = self.safe_patch("cache_manager.redis.Redis", new=AsyncMock())
        with patch.object(cache_manager, "DB_USER", ""), \
             patch.object(cache_manager, "DB_PASS", ""):
            with self.assertRaises(RuntimeError):
                await cache_manager.main()
        create_redis.assert_not_called()

    def safe_patch(self, target, **kwargs):
        patcher = patch(target, **kwargs)
        mock_obj = patcher.start()
        self.addCleanup(patcher.stop)
        return mock_obj


class DbEnvFileTests(unittest.TestCase):
    """Tests [@ANCHOR: COMM_cache_manager_config]

    The daemon runs as its own account, hamsd_cache_manager, and reads its PostgreSQL login only from the family key
    directory (keys/cache_manager/, odoo:hamsd_cache_manager). The old flat keys/cache_manager_db.env was deleted from
    hams1 on 2026-11-07 and there is no fallback to it: a missing login leaves the credentials empty and the daemon
    refuses to start (RequireDbCredentialsTests)."""

    def test_the_daemon_reads_only_the_family_directory_login(self):
        self.assertEqual(cache_manager.DB_ENV_FILE, "/opt/hams/etc/keys/cache_manager/cache_manager_db.env")
        self.assertNotIn("LEGACY_DB_ENV_FILE", vars(cache_manager))
        self.assertNotIn("_db_env_file", vars(cache_manager))
        path = os.path.join(os.path.dirname(os.path.abspath(__file__)), "cache_manager.py")
        with open(path, encoding="utf-8") as f:
            code = "".join(line for line in f if not line.lstrip().startswith("#"))
        self.assertNotIn("keys/cache_manager_db.env", code)

    def test_the_daemon_never_opens_the_daemon_key_manager_file(self):
        # keys/cache_manager.env is odoo:odoo 0600; as hamsd_cache_manager, load_dotenv() on it would raise at import.
        path = os.path.join(os.path.dirname(os.path.abspath(__file__)), "cache_manager.py")
        with open(path, encoding="utf-8") as f:
            code = "".join(line for line in f if not line.lstrip().startswith("#"))
        self.assertNotIn("keys/cache_manager.env", code)
        self.assertNotIn("ODOO_RPC", code)


class DbEnvFilePrecedenceTests(unittest.TestCase):
    """Tests [@ANCHOR: COMM_cache_manager_db_env_precedence]

    The file must not be loaded with override=True for every key: a test run
    serving its own slot database (DB_NAME=hams_test_s3) had the daemon LISTEN on the file's hams_test and never see the
    NOTIFY. The login must still beat a stale exported one."""

    def _apply(self, exported):
        with tempfile.NamedTemporaryFile("w", suffix=".env", delete=False) as f:
            f.write("DB_HOST=db\nDB_NAME=hams_test\nDB_USER=cache_manager_ro\nDB_PASS=real\n")
        self.addCleanup(os.unlink, f.name)
        environ = dict(exported)
        cache_manager._apply_db_env_file(f.name, environ)
        return environ

    def test_an_exported_database_name_is_kept(self):
        self.assertEqual(self._apply({"DB_NAME": "hams_test_s3"})["DB_NAME"], "hams_test_s3")

    def test_the_file_supplies_the_database_name_when_none_is_exported(self):
        self.assertEqual(self._apply({})["DB_NAME"], "hams_test")

    def test_the_files_login_beats_an_exported_one(self):
        environ = self._apply({"DB_USER": "odoo", "DB_PASS": "odoo"})
        self.assertEqual((environ["DB_USER"], environ["DB_PASS"]), ("cache_manager_ro", "real"))


class UnitFileTests(unittest.TestCase):
    """The shipped cache-manager.service must be one that works on a real host: a sample unit that
    points at /opt/odoo/addons and loads no Redis credentials, and that no deployment installs, leaves
    the global_cache_invalidation_counter nonexistent."""

    def setUp(self):
        path = os.path.join(os.path.dirname(os.path.abspath(__file__)), "cache-manager.service")
        with open(path, encoding="utf-8") as f:
            self.text = f.read()

    def test_unit_loads_the_redis_login(self):
        self.assertIn("EnvironmentFile=/opt/hams/etc/redis.env\n", self.text)

    def test_unit_runs_as_its_own_account_and_loads_no_odoo_key(self):
        self.assertIn("User=hamsd_cache_manager\nGroup=hamsd_cache_manager\n", self.text)
        self.assertNotIn("User=odoo", self.text)
        directives = "".join(line for line in self.text.splitlines(keepends=True) if not line.startswith("#"))
        self.assertNotIn("/opt/hams/etc/keys/", directives)
        for line in ("ProtectProc=invisible", "ProcSubset=pid", "UMask=0027", "RestrictSUIDSGID=true", "LockPersonality=true"):
            self.assertIn(line + "\n", self.text)
        self.assertNotIn("ReadWritePaths", self.text)

    def test_unit_runs_the_deployed_file_that_exists(self):
        self.assertNotIn("/opt/odoo/addons", self.text)
        self.assertIn(
            "ExecStart=/usr/bin/python3 /opt/hams/src/hams_open/distributed_redis_cache/daemons/cache_manager.py\n",
            self.text,
        )
        self.assertTrue(os.path.isfile(os.path.join(os.path.dirname(os.path.abspath(__file__)), "cache_manager.py")))


class _FakeRedis:
    """The calls broadcast_to_redis() makes, over a dict, with an outage switch."""

    def __init__(self, *keys):
        self.keys = set(keys)
        self.counter = 0
        self.down = False

    def _check(self):
        if self.down:
            raise cache_manager.redis.ConnectionError("down")

    async def scan_iter(self, match, count):
        self._check()
        for key in [k for k in self.keys if fnmatch.fnmatchcase(k, match)]:
            yield key

    async def delete(self, *keys):
        self._check()
        self.keys.difference_update(keys)

    def pipeline(self):
        fake = self

        class _Pipe:
            async def __aenter__(self):
                return self

            async def __aexit__(self, *exc):
                return False

            def publish(self, channel, payload):
                pass

            def incr(self, key):
                pass

            async def execute(self):
                fake._check()
                fake.counter += 1

        return _Pipe()


class OutageInvalidationTests(unittest.IsolatedAsyncioTestCase):
    # Tests [@ANCHOR: COMM_cache_manager_redis_publish]
    # Tests [@ANCHOR: distributed_redis_cache:COMM_cache_manager_loop_step]

    async def test_keys_of_an_invalidation_made_during_a_redis_outage_are_deleted_when_it_returns(self):
        stale = "d:distributed_cache:res.partner:get:w0:c1:abc"
        other = "d:distributed_cache:res.users:get:w0:c1:abc"
        fake = _FakeRedis(stale, other)
        fake.down = True
        conn = unittest.mock.MagicMock()
        conn.is_closed.return_value = False
        conn.execute = AsyncMock()
        with patch.object(cache_manager, "redis_client", fake), \
             patch.object(cache_manager, "_pending_invalidations", set()):
            await cache_manager.broadcast_to_redis('{"model": "res.partner", "dbname": "d"}')
            await cache_manager._loop_step([conn], AsyncMock())
            fake.down = False
            self.assertIn(stale, fake.keys)
            await cache_manager._loop_step([conn], AsyncMock())
            self.assertEqual(fake.keys, {other})
            self.assertEqual(fake.counter, 1)
            self.assertFalse(cache_manager._pending_invalidations)


class RedisDownErrorTests(unittest.IsolatedAsyncioTestCase):
    # Tests [@ANCHOR: distributed_redis_cache:COMM_cache_manager_bump_counter_on_connect]

    async def test_a_redis_error_on_the_connect_bump_is_logged_not_raised(self):
        fake = unittest.mock.MagicMock()
        fake.incr = AsyncMock(side_effect=cache_manager.redis.ConnectionError("down"))
        with patch.object(cache_manager, "redis_client", fake):
            with self.assertLogs(cache_manager.logger, "WARNING"):
                await cache_manager._bump_invalidation_counter()


class LoopStepTests(unittest.IsolatedAsyncioTestCase):
    # Tests [@ANCHOR: COMM_cache_manager_loop_step]

    async def test_a_failed_connect_is_retried_after_the_short_delay(self):
        reconnect = AsyncMock(return_value=False)
        delay = await cache_manager._loop_step([], reconnect)
        self.assertEqual(delay, cache_manager.RECONNECT_RETRY_SECONDS)
        self.assertLess(delay, cache_manager.HEALTH_CHECK_SECONDS)

    async def test_a_failed_reconnect_of_a_closed_connection_is_retried_after_the_short_delay(self):
        conn = unittest.mock.MagicMock()
        conn.is_closed.return_value = True
        reconnect = AsyncMock(return_value=False)
        delay = await cache_manager._loop_step([conn], reconnect)
        self.assertEqual(delay, cache_manager.RECONNECT_RETRY_SECONDS)

    async def test_a_healthy_connection_waits_the_health_check_period(self):
        conn = unittest.mock.MagicMock()
        conn.is_closed.return_value = False
        conn.execute = AsyncMock()
        reconnect = AsyncMock(return_value=True)
        delay = await cache_manager._loop_step([conn], reconnect)
        self.assertEqual(delay, cache_manager.HEALTH_CHECK_SECONDS)
        reconnect.assert_not_awaited()

    async def test_a_successful_connect_waits_the_health_check_period(self):
        conn = unittest.mock.MagicMock()
        conn.is_closed.return_value = False
        conn.execute = AsyncMock()
        conns = []

        async def reconnect():
            conns.append(conn)
            return True

        delay = await cache_manager._loop_step(conns, reconnect)
        self.assertEqual(delay, cache_manager.HEALTH_CHECK_SECONDS)


if __name__ == "__main__":
    unittest.main()
