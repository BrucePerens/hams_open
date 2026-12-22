# SPDX-License-Identifier: AGPL-3.0-or-later
"""The S3 service account's group reaches OCA's storage.backend only through the row hooks.grant_storage_backend_access
creates (the OCA addon grants base.group_system alone). The addon is not installed in test, so a model whose own ACL
also names only the system group (ir.config_parameter) stands in for it."""

from odoo.addons.hams_s3.hooks import grant_storage_backend_access
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase
from odoo.exceptions import AccessError
from odoo.tests import tagged

STAND_IN = "ir.config_parameter"


@tagged('post_install', '-at_install')
class TestStorageBackendAccess(HamsTransactionCase):

    def _service_env(self):
        return self.env["zero_sudo.security.utils"]._get_service_env("hams_s3.s3_manager_service_internal")

    # Tests [@ANCHOR: hams_s3_grant_storage_backend_access]
    def test_service_account_has_no_access_until_granted_then_can_read_write_create(self):
        with self.assertRaises(AccessError):
            self._service_env()[STAND_IN].search([("key", "=", "hams_s3.test_key")])
        self.assertTrue(grant_storage_backend_access(self.env, STAND_IN))
        svc = self._service_env()[STAND_IN]
        row = svc.create({"key": "hams_s3.test_key", "value": "a"})
        row.write({"value": "b"})
        self.assertEqual(svc.search([("key", "=", "hams_s3.test_key")]).value, "b")

    # Tests [@ANCHOR: hams_s3_grant_storage_backend_access]
    def test_grant_is_idempotent_and_skips_a_model_that_is_not_installed(self):
        self.assertTrue(grant_storage_backend_access(self.env, STAND_IN))
        self.assertFalse(grant_storage_backend_access(self.env, STAND_IN))
        self.assertFalse(grant_storage_backend_access(self.env, "storage.backend.not.installed"))
