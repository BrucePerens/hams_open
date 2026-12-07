# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Reword the Intellectual Property line on /compliance: the page now lists design applications as well as provisionals.

[@ANCHOR: compliance:post_migration_ip_description]

The compliance.document record sits in a noupdate block, so `-u compliance` never rewrites it on an installed database. This
changes the description only where it still has the old shipped text, so a site owner's own wording is left alone."""

OLD = (
    "Filed USPTO provisional patent applications and the project's open source publication status, including awareness of"
    " related third-party patent activity."
)
NEW = (
    "Filed USPTO provisional and design patent applications and the project's open source publication status, including"
    " awareness of related third-party patent activity."
)


def migrate(cr, version):
    if not version:
        return
    cr.execute(  # audit-ignore-sql: static SQL; the parameters are this file's own constants
        "UPDATE compliance_document SET description = %s WHERE description = %s"
        " AND id IN (SELECT res_id FROM ir_model_data WHERE module = 'compliance'"
        " AND name = 'doc_intellectual_property' AND model = 'compliance.document')",
        (NEW, OLD),
    )
