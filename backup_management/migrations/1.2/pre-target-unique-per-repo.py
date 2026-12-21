# Copyright © HAMS project. AGPL-3.0-or-later.
"""backup_management 1.2: a target is unique per (engine, target_path, pgbackrest_repo), so one pgBackRest stanza can have a
backup.config row for each repository (repo 2 on B2, repo 3 on /storage). This drops the old two-column constraint; the module
update then adds the three-column one under the same name. Kopia rows have pgbackrest_repo 0 (never NULL: the column default
is 0), so they stay unique per path.

[@ANCHOR: backup_management:migration_target_unique_per_repo]
Verified by [@ANCHOR: backup_management:test_migration_target_unique_per_repo]
Raw SQL on the cursor, idempotent."""


def migrate(cr, version):
    if not version:
        return
    cr.execute("SELECT 1 FROM information_schema.columns WHERE table_name = 'backup_config' AND column_name = 'pgbackrest_repo'")
    if cr.fetchone():
        cr.execute("UPDATE backup_config SET pgbackrest_repo = 0 WHERE pgbackrest_repo IS NULL")  # audit-ignore-sql: static SQL
    cr.execute("ALTER TABLE backup_config DROP CONSTRAINT IF EXISTS backup_config_target_uniq")  # audit-ignore-sql: static SQL
