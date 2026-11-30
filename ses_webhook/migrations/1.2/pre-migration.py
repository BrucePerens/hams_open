# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Keep only the SHA-256 of each SES webhook token. [@ANCHOR: ses_webhook:migrate_secret_token_hash]
Verified by [@ANCHOR: test_migration_ses_secret_token_hash]

ses_webhook_domain.secret_token (plain) becomes secret_token_hash (hex SHA-256, what the controller looks up). Existing
rows are hashed in place, so every webhook URL already given to AWS keeps working, then the plain column is dropped.
The URL can no longer be displayed: the administrator's "Create webhook URL" button makes a new one (and replaces
the old). Take the usual database backup first: the drop is not reversible without it. Idempotent. Plain SQL; the
log never holds a token."""
import logging

_logger = logging.getLogger(__name__)


def migrate(cr, version):
    cr.execute(
        "SELECT 1 FROM information_schema.columns WHERE table_name = 'ses_webhook_domain' AND column_name = 'secret_token'"
    )
    if not cr.fetchone():
        return
    cr.execute("ALTER TABLE ses_webhook_domain ADD COLUMN IF NOT EXISTS secret_token_hash varchar")
    cr.execute(
        "UPDATE ses_webhook_domain SET secret_token_hash = encode(sha256(convert_to(secret_token, 'UTF8')), 'hex') "
        "WHERE secret_token_hash IS NULL"
    )
    cr.execute("ALTER TABLE ses_webhook_domain DROP COLUMN secret_token")
    _logger.info("ses_webhook_domain: tokens replaced by their SHA-256 hashes")
