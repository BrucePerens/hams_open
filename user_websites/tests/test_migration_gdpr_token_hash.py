# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
import importlib.util
import os

from odoo.addons.user_websites.models.ham_gdpr_export_token import HamGdprExportToken
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase
from odoo.tests.common import tagged

MODULE_DIR = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def _migration():
    path = os.path.join(MODULE_DIR, "migrations", "0.14", "pre-migration.py")
    spec = importlib.util.spec_from_file_location("user_websites_pre_migration_0_14", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


@tagged("post_install", "-at_install")
class TestMigrationGdprTokenHash(HamsTransactionCase):
    # Tests [@ANCHOR: user_websites:migrate_gdpr_token_hash]
    # [@ANCHOR: test_migration_gdpr_token_hash]
    def test_existing_tokens_are_hashed_and_the_plain_column_dropped(self):
        cr = self.env.cr
        cr.execute("DELETE FROM ham_gdpr_export_token")
        cr.execute("ALTER TABLE ham_gdpr_export_token ALTER COLUMN token_hash DROP NOT NULL")
        cr.execute("ALTER TABLE ham_gdpr_export_token ADD COLUMN token varchar")
        cr.execute(
            "INSERT INTO ham_gdpr_export_token (user_id, token, consumed, name) VALUES (%s, %s, false, 'test')",
            (self.env.user.id, "test-old-plain-token"),
        )
        _migration().migrate(cr, "0.13")
        cr.execute("SELECT column_name FROM information_schema.columns WHERE table_name = 'ham_gdpr_export_token'")
        self.assertNotIn("token", [row[0] for row in cr.fetchall()])
        cr.execute("SELECT token_hash FROM ham_gdpr_export_token")
        self.assertEqual(cr.fetchall(), [(HamGdprExportToken._token_hash("test-old-plain-token"),)])
        _migration().migrate(cr, "0.13")  # idempotent
