# -*- coding: utf-8 -*-
# Copyright © Bruce Perens K6BP. All Rights Reserved.
# This software is released under the AGPL-3.0-or-later License.
from odoo.tests import tagged
from odoo.addons.zero_sudo.tests.common import HamsHttpCase


@tagged("post_install", "-at_install")
class TestBackupTour(HamsHttpCase):
    def test_backup_dashboard_tour(self):
        # Tests [@ANCHOR: backup_management:COMM_backup_dashboard_tour]
        # The menu and Backup Now are for Backup Administrators only: a Settings administrator is not one by implication
        # (test_path_and_restore_refusals), so give the tour's user the group.
        self.env.ref("base.user_admin").group_ids |= self.env.ref("backup_management.group_backup_admin")
        self.start_tour("/odoo?debug=1", "backup_dashboard_tour", login="admin")
