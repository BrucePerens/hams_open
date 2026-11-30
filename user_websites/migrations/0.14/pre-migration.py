# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Keep only the SHA-256 of each GDPR export token. [@ANCHOR: user_websites:migrate_gdpr_token_hash]
Verified by [@ANCHOR: test_migration_gdpr_token_hash]

ham_gdpr_export_token.token (plain) becomes token_hash (hex SHA-256, what the model looks up). Existing rows are
hashed in place, so a link minted before the upgrade still works for its five minutes, then the plain column is
dropped. Take the usual database backup first: the drop is not reversible without it. Idempotent (a second run
finds no `token` column). Plain SQL, no secrets in the log."""
import logging

_logger = logging.getLogger(__name__)


def migrate(cr, version):
    cr.execute(
        "SELECT 1 FROM information_schema.columns WHERE table_name = 'ham_gdpr_export_token' AND column_name = 'token'"
    )
    if not cr.fetchone():
        return
    cr.execute("ALTER TABLE ham_gdpr_export_token ADD COLUMN IF NOT EXISTS token_hash varchar")
    cr.execute("UPDATE ham_gdpr_export_token SET token_hash = encode(sha256(convert_to(token, 'UTF8')), 'hex') WHERE token_hash IS NULL")
    cr.execute("ALTER TABLE ham_gdpr_export_token DROP COLUMN token")
    _logger.info("ham_gdpr_export_token: tokens replaced by their SHA-256 hashes")
