# -*- coding: utf-8 -*-
# Copyright © Bruce Perens K6BP. All Rights Reserved.
# This software is released under the AGPL-3.0-or-later License.
import datetime

from odoo import fields
from odoo.tests.common import tagged
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase


@tagged("post_install", "-at_install")
class TestBackupHealthIncident(HamsTransactionCase):
    def test_backup_health_incident_clears_and_fires_again(self):
        # Tests [@ANCHOR: backup_management:resolve_backup_health]
        # Tests [@ANCHOR: backup_management:incident_source]
        # Tests [@ANCHOR: backup_management:COMM_cron_sync_all_backups]
        # A stale-backup incident that somebody acknowledged used to stay open for ever, and the next stale run (weeks
        # later) was counted into it without a page. It must resolve when the backup is fresh and page again after.
        config = self.env["backup.config"].create(
            {"name": "Health Incident Test", "engine": "kopia", "target_path": "/var/lib/odoo/backups/health_test"}
        )
        self.safe_patch_object(type(config), "action_sync_snapshots")
        self.safe_patch("odoo.addons.pager_duty.models.incident.redis_pool", None)  # no shared 60 s rate limit
        now = fields.Datetime.now()
        self.env.cr.execute(
            "UPDATE backup_config SET create_date = %s WHERE id = %s", (now - datetime.timedelta(hours=40), config.id)
        )
        config.invalidate_recordset(["create_date"])
        pager_uid = self.env["zero_sudo.security.utils"]._get_service_uid("pager_duty.user_pager_service_internal")
        Incident = self.env["pager.incident"].with_user(pager_uid)
        source = config._incident_source(True)

        def incidents(*states):
            return Incident.search([("source", "=", source), ("status", "in", states or ("open", "acknowledged"))])

        self.env["backup.config"].cron_sync_all_backups()
        first = incidents()
        self.assertEqual(len(first), 1, "a stale backup raises one incident")
        first.write({"status": "acknowledged"})

        snapshot = self.env["backup.snapshot"].create(
            {"config_id": config.id, "snapshot_id": "fresh", "start_time": now - datetime.timedelta(hours=1)}
        )
        self.env["backup.config"].cron_sync_all_backups()
        self.assertFalse(incidents(), "the incident resolves when the backup is fresh again")
        self.assertEqual(first.status, "resolved")

        snapshot.unlink()
        self.env["backup.config"].cron_sync_all_backups()
        again = incidents()
        self.assertEqual(len(again), 1)
        self.assertNotEqual(again, first, "a later stale run is a new incident, not a count on the old one")
        self.assertEqual(again.status, "open")
