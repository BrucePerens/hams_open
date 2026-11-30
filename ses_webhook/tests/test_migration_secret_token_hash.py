# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
import importlib.util
import os

from odoo.addons.zero_sudo.tests.common import HamsTransactionCase
from odoo.tests.common import tagged

MODULE_DIR = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def _migration():
    path = os.path.join(MODULE_DIR, "migrations", "1.2", "pre-migration.py")
    spec = importlib.util.spec_from_file_location("ses_webhook_pre_migration_1_2", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


@tagged("post_install", "-at_install")
class TestMigrationSecretTokenHash(HamsTransactionCase):
    # Tests [@ANCHOR: ses_webhook:migrate_secret_token_hash]
    # [@ANCHOR: test_migration_ses_secret_token_hash]
    def test_existing_tokens_are_hashed_and_the_plain_column_dropped(self):
        cr = self.env.cr
        cr.execute("DELETE FROM ses_webhook_domain")
        cr.execute("ALTER TABLE ses_webhook_domain ALTER COLUMN secret_token_hash DROP NOT NULL")
        cr.execute("ALTER TABLE ses_webhook_domain ADD COLUMN secret_token varchar")
        cr.execute(
            "INSERT INTO ses_webhook_domain (name, secret_token, company_id) VALUES ('migrate.example', 'test-old-plain-token', %s)",
            (self.env.company.id,),
        )
        _migration().migrate(cr, "1.1")
        cr.execute("SELECT column_name FROM information_schema.columns WHERE table_name = 'ses_webhook_domain'")
        self.assertNotIn("secret_token", [row[0] for row in cr.fetchall()])
        cr.execute("SELECT secret_token_hash FROM ses_webhook_domain")
        self.assertEqual(
            cr.fetchall(), [(self.env["ses.webhook.domain"]._token_hash("test-old-plain-token"),)])
        _migration().migrate(cr, "1.1")  # idempotent
