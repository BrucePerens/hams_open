# SPDX-License-Identifier: AGPL-3.0-or-later
"""pager_duty 1.4: info@ and postmaster@ become helpdesk tickets, not pager incidents.

Mail from outside the house must never reach the pager intake (2026-11-26: marketing spam to info@ became "[PAGER] ..." ticket 188).
The data file is noupdate, so a database that already has the two aliases keeps them on pager.incident; this points them at
hams_helpdesk.ticket, the model admin@ and support@ already use. Idempotent; a fresh install is created that way. Plain SQL with
static text."""


# [@ANCHOR: pager_duty:post_migration_info_postmaster_to_tickets]
# Points the info and postmaster mail aliases at hams_helpdesk.ticket.
# Verified by [@ANCHOR: pager_duty:test_post_migration_info_postmaster_to_tickets]
def migrate(cr, version):
    if not version:
        return
    cr.execute(  # audit-ignore-sql: static UPDATE of the two aliases that pointed at pager.incident
        """
        UPDATE mail_alias SET alias_model_id = (SELECT id FROM ir_model WHERE model = 'hams_helpdesk.ticket'),
                              alias_defaults = '{''priority'': ''1''}'
         WHERE alias_name IN ('info', 'postmaster')
           AND alias_model_id = (SELECT id FROM ir_model WHERE model = 'pager.incident')
           AND EXISTS (SELECT 1 FROM ir_model WHERE model = 'hams_helpdesk.ticket')
        """
    )
