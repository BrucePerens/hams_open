# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
# -*- coding: utf-8 -*-
"""Cleaning of the `content` field of blog.post and blog.blog in every stored language.

Both are declared sanitize=False, so nothing in the ORM cleans them, and the ORM reads one language at a time.
"""
from collections import Counter

from lxml import etree, html as lxml_html

from odoo.tools import SQL, html_sanitize
from psycopg2.extras import Json


# [@ANCHOR: user_websites:stored_content_exempt]
# Verified by [@ANCHOR: user_websites:test_member_content_translations]
def sanitize_exempt(env):
    """The callers whose raw markup create() and write() keep."""
    return (
        env.su
        or env.user.has_group("base.group_system")
        or env.user.has_group("user_websites.group_user_websites_administrator")
        or env.user.has_group("user_websites.group_user_websites_service_account")
    )


# [@ANCHOR: user_websites:stored_content_inventory]
# Verified by [@ANCHOR: user_websites:test_member_content_translations]
def _markup_inventory(value):
    """Every element and attribute in a fragment, counted, so that two versions can be compared for what was removed."""
    try:
        root = lxml_html.fragment_fromstring(value, create_parent="div")
    except (etree.ParserError, ValueError):
        return Counter([("unparsed", value)])
    found = Counter()
    for element in root.iter(etree.Element):
        found[(element.tag,)] += 1
        for name, attribute in element.attrib.items():
            found[(element.tag, name, attribute)] += 1
    return found


# [@ANCHOR: user_websites:stored_content_clean]
# Verified by [@ANCHOR: user_websites:test_member_content_translations]
def clean_stored_content(records, dry_run=False):
    """Sanitize every stored language of `content` for these records. Returns [{'model', 'id', 'lang'}] for each value
    the sanitizer removes something from; a value it would only reformat is left as it is."""
    if not records:
        return []
    cr = records.env.cr
    table = SQL.identifier(records._table)
    records.flush_recordset(["content"])
    cr.execute(SQL(
        "SELECT id, content FROM %s WHERE id = ANY(%s) AND content IS NOT NULL ORDER BY id %s",
        table, list(records.ids), SQL() if dry_run else SQL("FOR NO KEY UPDATE"),
    ))
    found = []
    for record_id, stored in cr.fetchall():
        cleaned = dict(stored)
        for lang, value in stored.items():
            if not value:
                continue
            safe = str(html_sanitize(value))
            if _markup_inventory(value) - _markup_inventory(safe):
                cleaned[lang] = safe
                found.append({"model": records._name, "id": record_id, "lang": lang})
        if cleaned != stored and not dry_run:
            cr.execute(SQL("UPDATE %s SET content = %s WHERE id = %s", table, Json(cleaned), record_id))
    if found and not dry_run:
        records.invalidate_recordset(["content"])
    return found


# [@ANCHOR: user_websites:stored_content_member_owned]
# Verified by [@ANCHOR: user_websites:test_member_content_translations]
def member_owned(model):
    """The records of `model` that a member, not staff, can write: group-owned, or owned by a non-administrator."""
    cr = model.env.cr
    cr.execute(SQL(
        "SELECT id, owner_user_id, user_websites_group_id FROM %s WHERE content IS NOT NULL ORDER BY id",
        SQL.identifier(model._table),
    ))
    rows = cr.fetchall()
    # all_group_ids, not has_group(): has_group() answers only about the current user for a non-superuser.
    staff_groups = [
        model.env.ref(xmlid).id
        for xmlid in ("base.group_system", "user_websites.group_user_websites_administrator")
    ]
    staff = set(
        model.env["res.users"]
        .with_context(active_test=False)
        .search([("id", "in", [owner for _id, owner, _group in rows if owner]), ("all_group_ids", "in", staff_groups)])
        .ids
    )
    return model.browse([rid for rid, owner, group in rows if group or (owner and owner not in staff)])
