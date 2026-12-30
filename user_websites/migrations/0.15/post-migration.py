# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Sanitize the translations of members' blogs and posts already stored.
Covered by tests/test_member_content_translations.py.

Values the sanitizer removes nothing from are not rewritten, so a second run changes nothing. To see what a run would
change without writing: env[model]._clean_stored_translations(dry_run=True) for blog.post and blog.blog."""
import logging

from odoo import api

_logger = logging.getLogger(__name__)


def migrate(cr, version):
    if not version:
        return
    # The module's own service account's environment, its id resolved with a plain query (no request user here).
    cr.execute(
        "SELECT res_id FROM ir_model_data WHERE module = 'user_websites' AND name = 'user_websites_service_account'"
        " AND model = 'res.users'"
    )
    row = cr.fetchone()
    if not row:
        return
    env = api.Environment(cr, row[0], {})
    for model in ("blog.post", "blog.blog"):
        for found in env[model]._clean_stored_translations():
            _logger.warning("user_websites: sanitized %s %s language %s", found["model"], found["id"], found["lang"])
