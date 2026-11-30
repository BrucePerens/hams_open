# SPDX-License-Identifier: AGPL-3.0-or-later
import importlib.util

from odoo.addons.zero_sudo.tests.common import HamsTransactionCase
from odoo.tests.common import tagged
from odoo.tools import file_path


@tagged("post_install", "-at_install")
class TestPostMigrationInfoPostmasterToTickets(HamsTransactionCase):
    # [@ANCHOR: pager_duty:test_post_migration_info_postmaster_to_tickets]
    # Tests [@ANCHOR: pager_duty:post_migration_info_postmaster_to_tickets]
    def test_aliases_still_on_pager_incident_move_to_tickets_and_others_stay(self):
        spec = importlib.util.spec_from_file_location(
            "pager_duty_post_migration_1_4", file_path("pager_duty/migrations/1.4/post-info-postmaster-to-tickets.py"))
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        incident_model = self.env["ir.model"]._get("pager.incident")
        ticket_model = self.env["ir.model"]._get("hams_helpdesk.ticket")
        Alias = self.env["mail.alias"]
        # A database upgraded from before the change has both aliases on pager.incident.
        old = Alias.search([("alias_name", "in", ("info", "postmaster"))])
        old.write({"alias_model_id": incident_model.id, "alias_defaults": "{'severity': 'low', 'incident_source_prefix': 'x'}"})
        support = Alias.search([("alias_name", "=", "support")])
        support_before = (support.alias_model_id, support.alias_defaults)
        module.migrate(self.env.cr, "1.3")
        module.migrate(self.env.cr, "1.3")  # idempotent
        self.env.invalidate_all()
        for alias in old:
            self.assertEqual(alias.alias_model_id, ticket_model, alias.alias_name)
            self.assertEqual(alias.alias_defaults, "{'priority': '1'}")
        self.assertEqual((support.alias_model_id, support.alias_defaults), support_before)
