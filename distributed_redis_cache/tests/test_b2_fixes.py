# SPDX-License-Identifier: AGPL-3.0-or-later

import datetime
import ast
import json
import os
from unittest.mock import MagicMock

from odoo.tests.common import tagged
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase
from odoo.addons.distributed_redis_cache import redis_pool
from odoo.addons.distributed_redis_cache import redis_cache
from odoo.addons.distributed_redis_cache.models import ir_http

import logging
_logger = logging.getLogger(__name__)

@tagged('post_install', '-at_install')
class TestB2Fixes(HamsTransactionCase):
    
    def setUp(self):
        super().setUp()
        redis_pool._db_configs = {}
        redis_pool._custom_pools = {}
        # The settings tests below leave this worker's cached Redis configuration pointing at the fresh host and password they saved
        # (the transaction rolls back, the process-level cache does not): every later test in the process that opens a Redis
        # connection (user_websites' TestAdvancedEdgeCases in round 218: AUTH without a password configured) then used it. Drop it again.
        self.addCleanup(redis_pool._db_configs.clear)
        self.addCleanup(redis_pool._custom_pools.clear)
            
    def test_b2_1_redis_pool_caching(self):

        env_mock = MagicMock()
        env_mock.cr.dbname = "test_db"
        sec_mock = MagicMock()
        sec_mock._get_system_param.side_effect = ["redis", "6379", "password"] * 5
        env_mock.__getitem__.return_value.with_context.return_value = sec_mock
        
        redis_pool.get_redis_connection(env_mock)
        redis_pool.get_redis_connection(env_mock)
        
        self.assertEqual(sec_mock._get_system_param.call_count, 3, "Should cache by dbname and not query again")

    def test_b2_2_cache_key_secondary_companies(self):

        @redis_cache.distributed_cache()
        def dummy_method(self):
            return "ok"
            
        class MockSelf:
            def __init__(self, allowed_companies):
                self.env = type("Env", (), {
                    "context": {"allowed_company_ids": allowed_companies},
                    "cr": type("cr", (), {"dbname": "test"})
                })
                self._name = "test.model"

        with redis_cache.LRU_LOCK:
            redis_cache._local_cache.clear()
            
        self.safe_patch('odoo.addons.distributed_redis_cache.redis_cache.redis_pool', None)
        obj1 = MockSelf([1, 2])
        dummy_method(obj1)
        
        obj2 = MockSelf([1, 3])
        dummy_method(obj2)
            
        with redis_cache.LRU_LOCK:
            keys = list(redis_cache._local_cache)

        self.assertEqual(len(keys), 2, "Cache keys should differentiate between different secondary companies")

    def test_b2_2b_cache_key_company_fallback_without_context(self):
        # test_b2_2 above only covers the case
        # where "allowed_company_ids" IS explicitly set in context -- the
        # overwhelming majority of real calls (any backend RPC, cron job,
        # or controller call that doesn't go through the web client's own
        # company switcher) never set it at all. The decorator's own
        # "[!] SECURITY: Multi-tenant isolation is enforced via ...
        # company_id in the cache key" comment would be false for
        # exactly that majority case if, with no "allowed_company_ids" in
        # context, the key fell back to a hardcoded "0" regardless
        # of which company was actually active: two different users in
        # two different companies calling the same method with the same
        # arguments and no explicit company context would get the IDENTICAL
        # cache key. Prove the real fallback (self.env.companies)
        # differentiates them.
        @redis_cache.distributed_cache()
        def dummy_method(self):
            return "ok"

        class MockSelf:
            def __init__(self, company_ids):
                self.env = type("Env", (), {
                    "context": {},
                    "cr": type("cr", (), {"dbname": "test"}),
                    "companies": type("companies", (), {"ids": company_ids})(),
                })
                self._name = "test.model"

        with redis_cache.LRU_LOCK:
            redis_cache._local_cache.clear()

        self.safe_patch('odoo.addons.distributed_redis_cache.redis_cache.redis_pool', None)
        obj1 = MockSelf([1])
        dummy_method(obj1)

        obj2 = MockSelf([2])
        dummy_method(obj2)

        with redis_cache.LRU_LOCK:
            keys = list(redis_cache._local_cache)

        self.assertEqual(
            len(keys), 2,
            "Two different active companies (no explicit allowed_company_ids "
            "context) must not collide on the same cache key.",
        )

    def test_b2_2c_cache_key_company_order_is_normalized(self):
        # A caller-supplied "allowed_company_ids" of [1, 2] and [2, 1] is
        # the SAME real scope in a different order -- these must hash to
        # the SAME cache key, not two different ones (which would just
        # waste cache slots without ever being a security problem, but is
        # still a real correctness/efficiency defect the un-sorted
        # ",".join() used to have).
        @redis_cache.distributed_cache()
        def dummy_method(self):
            return "ok"

        class MockSelf:
            def __init__(self, allowed_companies):
                self.env = type("Env", (), {
                    "context": {"allowed_company_ids": allowed_companies},
                    "cr": type("cr", (), {"dbname": "test"}),
                })
                self._name = "test.model"

        with redis_cache.LRU_LOCK:
            redis_cache._local_cache.clear()

        self.safe_patch('odoo.addons.distributed_redis_cache.redis_cache.redis_pool', None)
        # Test-harness fix: `_get_hash()` includes `self` itself in the
        # hashed args (see `wrapper`'s own `_get_hash(self, ...)` call).
        # `_serialize()` only special-cases a real `models.Model` instance
        # (which serializes stably as "model_name(sorted_ids)"); a plain
        # mock object falls through to `str(obj)`, whose default identity-
        # based repr differs between any two Python object instances
        # regardless of their logical content. Using two separate
        # MockSelf() instances here would make the cache key differ on
        # object identity alone, independent of whether the company-list
        # sorting under test is correct -- reuse ONE instance and mutate
        # its own context between calls so the only thing that changes is
        # the company-id ordering this test actually means to exercise.
        obj = MockSelf([1, 2])
        dummy_method(obj)

        obj.env.context = {"allowed_company_ids": [2, 1]}
        dummy_method(obj)

        with redis_cache.LRU_LOCK:
            keys = list(redis_cache._local_cache)

        self.assertEqual(
            len(keys), 1,
            "The same set of companies in a different order must produce "
            "the same cache key.",
        )

    # Tests [@ANCHOR: distributed_redis_cache_ir_http_ir_http]
    def test_b2_3_banned_local_imports(self):
        # ir_http.py's _authenticate does not import
        # _local_cache/LRU_LOCK directly -- both call sites (ir.http and
        # ir.cron, see COMM_cron_cache_interceptor) share one
        # poll_and_clear_local_cache() helper in redis_cache.py instead of
        # duplicating the poll-and-clear logic. The anti-pattern this test
        # guards against (an import placed inside a function body rather
        # than at module level, so it re-executes on every call) still
        # applies to that helper's own import.
        with open(ir_http.__file__, "r") as f:
            content = f.read()

        tree = ast.parse(content)
        found_import = False
        inside_func = False
        for node in ast.walk(tree):
            if isinstance(node, ast.FunctionDef):
                for child in ast.walk(node):
                    if isinstance(child, ast.ImportFrom):
                        if child.module == "odoo.addons.distributed_redis_cache.redis_cache":
                            for name in child.names:
                                if name.name == "poll_and_clear_local_cache":
                                    inside_func = True
            elif isinstance(node, ast.ImportFrom):
                if node.module == "odoo.addons.distributed_redis_cache.redis_cache":
                    for name in node.names:
                        if name.name == "poll_and_clear_local_cache":
                            found_import = True

        self.assertTrue(found_import, "Imports must be present")
        self.assertFalse(inside_func, "Imports must be at module level")

    def test_b2_4_ai_laziness_getattr(self):

        with open(ir_http.__file__, "r") as f:
            content = f.read()
        self.assertNotIn("getattr(cls", content, "Use explicit try...except instead of getattr")
        self.assertNotIn('getattr(cls, "_last_cache_counter"', content)

    def test_b2_5_readme_external_dependencies(self):

        readme_path = os.path.join(os.path.dirname(redis_pool.__file__), "README.md")
        with open(readme_path, "r") as f:
            content = f.read()
        self.assertIn("External Dependencies", content)
        self.assertIn("python-dotenv", content)

    def test_b2_6_pickle_serialization(self):

        @redis_cache.distributed_cache()
        def return_datetime(self):
            return datetime.datetime(2025, 1, 1, 12, 0, 0)
            
        class MockSelf:
            def __init__(self):
                self.env = type("Env", (), {
                    "context": {},
                    "cr": type("cr", (), {"dbname": "test"}),
                    # distributed_cache()'s
                    # company-id fallback reads self.env.companies when
                    # "allowed_company_ids" is absent from context.
                    "companies": type("companies", (), {"ids": []})(),
                })
                self._name = "test.model"

        with redis_cache.LRU_LOCK:
            redis_cache._local_cache.clear()
            
        mock_redis = MagicMock()
        mock_redis.get.return_value = None
        
        self.safe_patch('odoo.addons.distributed_redis_cache.redis_cache.get_redis_connection', MagicMock(return_value=mock_redis))
        self.safe_patch('odoo.addons.distributed_redis_cache.redis_cache.redis', MagicMock())
        self.safe_patch('odoo.addons.distributed_redis_cache.redis_cache.redis_pool', MagicMock())
        
        obj = MockSelf()
        res1 = return_datetime(obj)
        
        mock_redis.setex.assert_called_once()
        args, kwargs = mock_redis.setex.call_args
        data = args[2]
        
        mock_redis.get.return_value = data
        
        with redis_cache.LRU_LOCK:
            redis_cache._local_cache.clear()
            
        res2 = return_datetime(obj)
                    
        self.assertEqual(type(res1), datetime.datetime)
        self.assertEqual(type(res2), datetime.datetime)

    def test_b2_7_redis_pool_unsafe_type_casting(self):

        env_mock = MagicMock()
        env_mock.cr.dbname = "test_db7"
        sec_mock = MagicMock()
        sec_mock._get_system_param.side_effect = ["redis", "invalid_port", "password", "redis", "invalid_port", "password"]
        env_mock.__getitem__.return_value.with_context.return_value = sec_mock

        connection = redis_pool.get_redis_connection(env_mock)
        self.assertEqual(
            connection.connection_pool.connection_kwargs["port"],
            redis_pool.REDIS_PORT_DEFAULT,
            "a port that is not a number falls back to the default port",
        )
        self.assertEqual(redis_pool._db_configs["test_db7"][1], redis_pool.REDIS_PORT_DEFAULT)

    def test_b2_8_parameter_mismatch(self):

        env_mock = MagicMock()
        env_mock.cr.dbname = "test_db8"
        sec_mock = MagicMock()
        sec_mock._get_system_param.side_effect = ["redis", "6379", "password", "redis", "6379", "password"]
        env_mock.__getitem__.return_value.with_context.return_value = sec_mock
        
        redis_pool.get_redis_connection(env_mock)
        calls = sec_mock._get_system_param.call_args_list
        keys = [call[0][0] for call in calls]
        self.assertIn("distributed_redis_cache.redis_password", keys)
        self.assertNotIn("distributed_redis_cache.redis_pass", keys)

    def test_b2_9_flake8_unused_variable(self):

        config_model_path = os.path.join(os.path.dirname(redis_pool.__file__), "models", "distributed_cache_config.py")
        with open(config_model_path, "r") as f:
            content = f.read()
        self.assertNotIn("integration_active =", content)
        self.assertNotIn("distributed_redis_cache.test_integration_active", content)

    def test_b2_10_settings_save_invalidates_the_redis_pool_cache(self):
        # Tests [@ANCHOR: distributed_redis_cache:res_config_settings_set_values]
        # get_redis_connection() caches the
        # resolved (host, port, password) tuple in `_db_configs`, and nothing
        # else invalidates it -- so saving new Redis settings from
        # Settings > Technical would have no effect on an already-running
        # worker (including the "Check Redis Status"
        # button, whose entire purpose is to verify the config an admin
        # just changed) until that worker was restarted. Prove
        # ResConfigSettings.set_values() now pops this worker's own
        # cached entry so the next get_redis_connection() call re-reads
        # the freshly-saved parameters instead of the stale tuple.
        dbname = self.env.cr.dbname
        redis_pool._db_configs[dbname] = ("stale-host", 1234, "stale-pass")
        # The cache is process-wide and outlives the rolled-back transaction: leave no fake password behind for
        # every later test of this process (form_shield's reset_shield_state read "fresh-pass" and failed AUTH).
        self.addCleanup(redis_pool.clear_db_config_cache, dbname)

        settings = self.env["res.config.settings"].create({
            "redis_host": "fresh-host",
            "redis_port": 6380,
            "redis_password": "fresh-pass",
        })
        settings.set_values()

        # The stale tuple must be gone. The entry is either absent, or already rebuilt from the freshly saved
        # settings: with the cloudflare module installed in the same database its own set_values() publishes the
        # trusted address list to Redis straight after this one, and that call resolves the new configuration.
        self.assertIn(
            redis_pool._db_configs.get(dbname), (None, ("fresh-host", 6380, "fresh-pass")),
            "Saving Redis settings must invalidate this worker's cached "
            "connection config, not leave the stale tuple in place.",
        )

    def test_b2_11_settings_save_also_notifies_other_workers(self):
        # Tests [@ANCHOR: distributed_redis_cache:res_config_settings_set_values]
        # test_b2_10 above only proves the SAME worker's own _db_configs entry is cleared; every
        # OTHER worker process would keep the stale tuple until restarted. Proves set_values() also fires the real cross-worker
        # invalidation signal (pg_notify on the same "distributed_cache_invalidation" channel
        # notify_model_invalidation() uses for real model-cache invalidation, relayed by the real
        # cache_manager.py daemon -- proven end to end in test_cache_manager_real.py, not
        # re-proven here) with a payload shape that daemon actually accepts (a truthy "model" and
        # "dbname", the only two things it validates -- see cache_manager.py's own
        # broadcast_to_redis()).
        self.addCleanup(redis_pool.clear_db_config_cache, self.env.cr.dbname)
        settings = self.env["res.config.settings"].create({
            "redis_host": "fresh-host-2",
            "redis_port": 6381,
            "redis_password": "fresh-pass-2",
        })
        notify_calls = []
        real_execute = type(self.env.cr).execute

        def spy_execute(cr_self, query, params=None, **kwargs):
            if params and params[0] == "distributed_cache_invalidation":
                notify_calls.append(params)
            return real_execute(cr_self, query, params, **kwargs)

        self.safe_patch_object(type(self.env.cr), "execute", new=spy_execute)

        settings.set_values()

        self.assertEqual(
            len(notify_calls), 1,
            "set_values() must fire exactly one pg_notify on the "
            "distributed_cache_invalidation channel for other workers to relay.",
        )
        payload = json.loads(notify_calls[0][1])
        self.assertTrue(payload.get("model"), "cache_manager.py's broadcast_to_redis() drops any payload with a falsy 'model'.")
        self.assertEqual(payload.get("dbname"), self.env.cr.dbname)

    def test_b2_12_poll_and_clear_local_cache_also_clears_another_workers_stale_db_config(self):
        # Tests [@ANCHOR: distributed_redis_cache:COMM_poll_and_clear_local_cache]
        # The OTHER half of the cross-worker invalidation -- once the invalidation signal above reaches Redis (via the real
        # daemon, proven separately), every OTHER worker's own next poll_and_clear_local_cache()
        # call (already running on every request/cron dispatch) must notice the counter changed
        # and clear ITS OWN stale _db_configs entry too, not just _local_cache. Uses a fake Redis
        # client so the counter change is deterministic, matching
        # test_cron_dispatch_actually_clears_a_stale_l1_entry's own established style in
        # test_cron_cache_interceptor.py.
        dbname = self.env.cr.dbname
        redis_pool._db_configs[dbname] = ("stale-host", 1234, "stale-pass")
        # The cache is process-wide and outlives the rolled-back transaction: leave no fake password behind for
        # every later test of this process (form_shield's reset_shield_state read "fresh-pass" and failed AUTH).
        self.addCleanup(redis_pool.clear_db_config_cache, dbname)
        redis_cache._last_cache_counter = "old-counter-value"

        class FakeRedis:
            def get(self, key):
                assert key == "global_cache_invalidation_counter"
                return "new-counter-value"

        self.safe_patch(
            "odoo.addons.distributed_redis_cache.redis_cache.get_redis_connection",
            return_value=FakeRedis(),
        )

        redis_cache.poll_and_clear_local_cache(self.env)

        self.assertNotIn(
            dbname, redis_pool._db_configs,
            "a changed invalidation counter must clear this worker's stale _db_configs entry too, "
            "the same as it already clears _local_cache.",
        )

    def test_poll_failure_flushes_local_cache_when_redis_returns(self):
        # Tests [@ANCHOR: distributed_redis_cache:COMM_poll_and_clear_local_cache]
        # A write made while Redis was unreachable never bumped the invalidation counter, so a worker that saw the same
        # counter value before and after the outage would keep its (never-expiring) L1 entries forever. A failed poll
        # must make the next successful poll flush L1 even though the counter did not change.
        redis_cache._last_cache_counter = "same-counter"
        redis_cache._local_cache["k"] = "stale"

        class DownRedis:
            def get(self, key):
                raise redis_cache.redis.ConnectionError("down")

        class UpRedis:
            def get(self, key):
                return "same-counter"

        self.safe_patch(
            "odoo.addons.distributed_redis_cache.redis_cache.get_redis_connection",
            return_value=DownRedis(),
        )
        redis_cache.poll_and_clear_local_cache(self.env)
        self.assertIn("k", redis_cache._local_cache, "an unreachable Redis alone must not flush L1 (it is the fallback).")
        self.safe_patch(
            "odoo.addons.distributed_redis_cache.redis_cache.get_redis_connection",
            return_value=UpRedis(),
        )
        redis_cache.poll_and_clear_local_cache(self.env)
        self.assertNotIn("k", redis_cache._local_cache, "the first good poll after a failed one must flush L1.")
        redis_cache._local_cache["k2"] = "fresh"
        redis_cache.poll_and_clear_local_cache(self.env)
        self.assertIn("k2", redis_cache._local_cache, "only one flush per outage.")

    def test_clear_db_config_cache_drops_only_the_named_databases_entry(self):
        # Tests [@ANCHOR: distributed_redis_cache:clear_db_config_cache]
        redis_pool._db_configs["db_a"] = ("host-a", 6379, None)
        redis_pool._db_configs["db_b"] = ("host-b", 6380, "pw")

        redis_pool.clear_db_config_cache("db_a")

        self.assertNotIn("db_a", redis_pool._db_configs)
        self.assertEqual(redis_pool._db_configs["db_b"], ("host-b", 6380, "pw"))
        # A database with no cached entry is not an error.
        redis_pool.clear_db_config_cache("never_cached")



@tagged("post_install", "-at_install")
class TestRedisPasswordMask(HamsTransactionCase):
    def test_settings_mask_the_stored_redis_password(self):
        # Tests [@ANCHOR: distributed_redis_cache:res_config_settings_get_values_masks_password]
        self.addCleanup(redis_pool.clear_db_config_cache, self.env.cr.dbname)
        params = self.env["ir.config_parameter"]
        param = "distributed_redis_cache.redis_password"
        params.set_param(param, "STORED_REDIS_SECRET")
        settings = self.env["res.config.settings"]
        values = settings.default_get(list(settings._fields))
        self.assertEqual(values["redis_password"], "********")
        self.assertNotIn("STORED_REDIS_SECRET", str(values))
        # Saving with the mask untouched keeps the stored password; a new value replaces it; blank clears it.
        settings.create({"redis_password": "********"}).set_values()
        self.assertEqual(params.get_param(param), "STORED_REDIS_SECRET")
        settings.create({"redis_password": "NEW_PASS"}).set_values()
        self.assertEqual(params.get_param(param), "NEW_PASS")
        settings.create({"redis_password": False}).set_values()
        self.assertFalse(params.get_param(param))
