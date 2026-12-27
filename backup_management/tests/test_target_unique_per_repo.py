# Copyright © Bruce Perens K6BP. All Rights Reserved.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
"""One pgBackRest stanza can be backed up to several repositories (repo 2 on B2, repo 3 on /storage), each with its own
backup.config row, snapshots and stale alert. A target stays unique per (engine, path, repository); kopia rows (repository 0)
stay unique per path."""
import importlib.util
import os

import psycopg2
from odoo.tools import mute_logger
from odoo.tests.common import tagged

from odoo.addons.zero_sudo.tests.common import HamsTransactionCase

_MIGRATION = os.path.join(os.path.dirname(__file__), "..", "migrations", "1.2", "pre-target-unique-per-repo.py")


@tagged("post_install", "-at_install")
class TestTargetUniquePerRepo(HamsTransactionCase):
    def _pg(self, name, repo, **extra):
        vals = {"name": name, "engine": "pgbackrest", "target_path": "hams_prod", "storage_type": "local",
                "pgbackrest_repo": repo}
        vals.update(extra)
        return self.env["backup.config"].create(vals)

    def _refused(self, vals):
        with self.assertRaises(psycopg2.IntegrityError), mute_logger("odoo.sql_db"):
            with self.env.cr.savepoint():
                self.env["backup.config"].create(vals)
                self.env.flush_all()

    # [@ANCHOR: backup_management:test_target_unique_per_repo]
    def test_same_stanza_on_two_repositories_is_allowed_with_separate_snapshots(self):
        # Tests [@ANCHOR: backup_management:backup_config_target_uniq]
        repo2 = self._pg("PG repo2", 2)
        repo3 = self._pg("PG repo3", 3)
        snap2 = self.env["backup.snapshot"].create({"config_id": repo2.id, "snapshot_id": "20261221-000000F"})
        snap3 = self.env["backup.snapshot"].create({"config_id": repo3.id, "snapshot_id": "20261221-000000F"})
        self.assertNotEqual(snap2, snap3)
        self.assertIn("--repo=3", snap3.restore_command)
        self.assertIn("--repo=2", snap2.restore_command)

    def test_same_stanza_same_repository_is_refused(self):
        # Tests [@ANCHOR: backup_management:backup_config_target_uniq]
        self._pg("PG repo3", 3)
        self._refused({"name": "PG repo3 again", "engine": "pgbackrest", "target_path": "hams_prod",
                       "storage_type": "local", "pgbackrest_repo": 3})

    def test_kopia_path_stays_unique(self):
        # Tests [@ANCHOR: backup_management:backup_config_target_uniq]
        vals = {"name": "K1", "engine": "kopia", "target_path": "/var/lib/odoo/backups/uniq_k", "storage_type": "local"}
        self.env["backup.config"].create(vals)
        self._refused(dict(vals, name="K2"))

    # [@ANCHOR: backup_management:test_migration_target_unique_per_repo]
    def test_migration_drops_the_old_constraint(self):
        # Tests [@ANCHOR: backup_management:migration_target_unique_per_repo]
        cr = self.env.cr
        cr.execute("ALTER TABLE backup_config DROP CONSTRAINT IF EXISTS backup_config_target_uniq")
        cr.execute("ALTER TABLE backup_config ADD CONSTRAINT backup_config_target_uniq UNIQUE (engine, target_path)")
        spec = importlib.util.spec_from_file_location("backup_target_uniq_migration", _MIGRATION)
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        module.migrate(cr, "1.1")
        module.migrate(cr, "1.1")  # idempotent
        cr.execute("SELECT 1 FROM pg_constraint WHERE conname = 'backup_config_target_uniq'")
        self.assertFalse(cr.fetchone())
        cr.execute("ALTER TABLE backup_config ADD CONSTRAINT backup_config_target_uniq UNIQUE (engine, target_path, pgbackrest_repo)")
