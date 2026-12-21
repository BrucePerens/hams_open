# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase
from odoo.tests.common import tagged


@tagged("post_install", "-at_install")
class TestSupportMenuItem(HamsTransactionCase):
    """The "Support" website menu item for /my/tickets."""

    # [@ANCHOR: test_hams_helpdesk_support_menu_item]
    # Tests [@ANCHOR: hams_helpdesk:member_menu_item]
    def test_support_item_is_member_only_and_points_at_tickets(self):
        item = self.env.ref("hams_helpdesk.menu_hams_support")
        self.assertEqual(item.url, "/my/tickets")
        groups = item.group_ids
        self.assertIn(self.env.ref("base.group_portal"), groups)
        self.assertIn(self.env.ref("base.group_user"), groups)
        public = self.env.ref("base.public_user")
        visible = (
            self.env["website.menu"]
            .with_user(public)
            .search([("id", "=", item.id)])
        )
        self.assertFalse(visible)


@tagged("post_install", "-at_install")
class TestHelpdeskBackendMenuGroups(HamsTransactionCase):
    """The back-office Helpdesk app is shown to helpdesk staff only."""

    # [@ANCHOR: test_hams_helpdesk_backend_menu_is_for_helpdesk_staff]
    # Tests [@ANCHOR: hams_helpdesk:helpdesk_menu_groups]
    def test_backend_menu_is_hidden_from_internal_users_outside_the_helpdesk(self):
        root = self.env.ref("hams_helpdesk.menu_hams_helpdesk_root")
        staff_group = self.env.ref("hams_helpdesk.group_helpdesk_user")
        self.assertEqual(root.group_ids, staff_group)
        plain = self.env["res.users"].create({
            "name": "Plain Staff", "login": "plain_staff_menu_test", "group_ids": [(6, 0, [self.env.ref("base.group_user").id])]})
        staff = self.env["res.users"].create({
            "name": "Helpdesk Staff", "login": "helpdesk_staff_menu_test",
            "group_ids": [(6, 0, [self.env.ref("base.group_user").id, staff_group.id])]})
        menus = self.env["ir.ui.menu"]
        self.assertNotIn(root.id, menus.with_user(plain)._visible_menu_ids())
        self.assertIn(root.id, menus.with_user(staff)._visible_menu_ids())
        for name in ("menu_hams_helpdesk_tickets", "menu_hams_helpdesk_my_shift"):
            self.assertNotIn(self.env.ref("hams_helpdesk.%s" % name).id, menus.with_user(plain)._visible_menu_ids())
