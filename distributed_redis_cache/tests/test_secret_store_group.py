# -*- coding: utf-8 -*-
# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Group `redis` of hams_module_secrets_from_store: `distributed_redis_cache.redis_password` comes from the secret store and the
database row never holds the secret. Test values only. Story: zero_sudo/docs/stories/secret_store_tier_a.md
("Module secrets")."""

from odoo.exceptions import UserError
from odoo.tests import tagged

from odoo.addons.distributed_redis_cache import redis_pool
from odoo.addons.zero_sudo.daemon import secret_store as ss
from odoo.addons.zero_sudo.models import module_secrets as ms
from odoo.addons.zero_sudo.models.core_secrets import MOVED_MARKER
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase

KEY = "distributed_redis_cache.redis_password"
DB_VALUE = "test-redis-database-copy-0000"
STORE_VALUE = "test-redis-store-copy-1111"


class _DictBackend:
    label = "test"

    def __init__(self, values):
        self.values = values

    def get(self, name):
        return self.values.get(ss.check_name(name))


@tagged("post_install", "-at_install")
class TestRedisSecretStoreGroup(HamsTransactionCase):

    def setUp(self):
        super().setUp()
        self.icp = self.env["ir.config_parameter"]
        self.store_values = {KEY: STORE_VALUE}
        self.store_calls = []

        def fake_store():
            self.store_calls.append(1)
            return ss.SecretStore([_DictBackend(self.store_values)])

        self.safe_patch_object(ms, "module_secret_store", side_effect=fake_store)
        # set_values() publishes to Redis, which caches this test's store password process-wide; drop it afterwards.
        self.addCleanup(redis_pool.clear_db_config_cache, self.env.cr.dbname)

    def _group(self, on):
        self.safe_patch_object(ms, "enabled_groups", return_value=frozenset({"redis"}) if on else frozenset())

    def _row(self):
        self.env.flush_all()
        self.env.cr.execute("SELECT value FROM ir_config_parameter WHERE key = %s", [KEY])
        row = self.env.cr.fetchone()
        return row and row[0]

    def _set_db(self, value):
        self.env.cr.execute(
            "INSERT INTO ir_config_parameter (key, value) VALUES (%s, %s) "
            "ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value", [KEY, value])
        self.env.invalidate_all()
        self.env.registry.clear_cache("stable")

    # Tests [@ANCHOR: zero_sudo:module_secrets_get_param]
    def test_group_off_reads_the_database_and_never_the_store(self):
        self._group(False)
        self._set_db(DB_VALUE)
        self.assertEqual(self.env["zero_sudo.security.utils"]._get_system_param(KEY), DB_VALUE)
        self.assertEqual(self.store_calls, [])

    # Tests [@ANCHOR: zero_sudo:module_secrets_get_param]
    # Tests [@ANCHOR: zero_sudo:module_secrets_db_value]
    # Tests [@ANCHOR: zero_sudo:module_secrets_clear_from_database]
    def test_group_on_serves_the_store_and_keeps_the_secret_out_of_the_database(self):
        self._set_db(DB_VALUE)
        self._group(True)
        self.assertEqual(ms.param_keys(), (KEY,))
        self.assertEqual(self.env["zero_sudo.security.utils"]._get_system_param(KEY), STORE_VALUE)
        with self.assertRaises(UserError):
            self.icp.set_param(KEY, "test-typed-value")
        with self.assertRaises(UserError):
            self.icp._hams_module_secrets_clear_from_database()  # the database copy differs from the store
        self._set_db(STORE_VALUE)
        self.assertEqual(self.icp._hams_module_secrets_clear_from_database(), [KEY])
        self.assertEqual(self._row(), MOVED_MARKER)
        self.env.cr.execute("SELECT key FROM ir_config_parameter WHERE value LIKE 'test-redis-%%'")
        self.assertEqual(self.env.cr.fetchall(), [])
        self.assertEqual(self.env["zero_sudo.security.utils"]._get_system_param(KEY), STORE_VALUE)

    # Tests [@ANCHOR: zero_sudo:module_secrets_check_store]
    def test_group_on_refuses_to_load_when_the_store_lacks_a_value_the_database_has(self):
        self._set_db(DB_VALUE)
        self._group(True)
        self.store_values.clear()
        with self.assertRaises(ss.SecretNotFound):
            self.icp._check_module_secrets_in_store()

    # Tests [@ANCHOR: distributed_redis_cache:res_config_settings_set_values]
    def test_saving_the_mask_never_copies_the_store_value_into_the_settings_table(self):
        # The settings row is a (transient) database row: the store value must not be written into it either.
        self._group(True)
        settings = self.env["res.config.settings"].create({"redis_password": "********"})
        settings.set_values()
        self.env.flush_all()
        self.env.cr.execute("SELECT redis_password FROM res_config_settings WHERE id = %s", [settings.id])
        self.assertNotIn("test-redis-", str(self.env.cr.fetchone()))
