# Story: Selecting a pgBackRest repository defined on the host [@ANCHOR: backup_management:COMM_story_pgbackrest_repository_selection]

A backup configuration can name a pgBackRest repository that is defined only in `/etc/pgbackrest/pgbackrest.conf` on the host (its storage settings and any cipher
passphrase stay in that file and never travel in the job payload).

## The Process
1. The backup configuration's `pgbackrest_repo` field is read by `_pgbackrest_repo_number()` [@ANCHOR: backup_management:_pgbackrest_repo_number].
2. An absent, empty or zero value means the legacy behaviour: the daemon describes repository 1 itself from the configuration row.
3. A whole number from 1 to 256, or a string of digits, selects that repository; the daemon passes `--repo=N` and sends no storage keys.
4. Anything else (a negative number, a number over 256, text, a list, a boolean or a fractional number) is refused with an error before any command is built.

## Verification
`TestPgbackrestRepoNumber` in `daemon/test_main.py` runs each rule above.

## One stanza, several repositories

* **Story:** As a backup administrator, I want one `backup.config` row per repository for the same pgBackRest stanza (repo 2 on B2, repo 3 on `/storage`), each with its own snapshots, jobs and stale alert, so a target is unique per engine, path and repository number; kopia rows have repository 0 and stay unique per path -> [@ANCHOR: backup_management:backup_config_target_uniq]; existing databases drop the old constraint through [@ANCHOR: backup_management:migration_target_unique_per_repo]. Verified by [@ANCHOR: backup_management:test_target_unique_per_repo] and [@ANCHOR: backup_management:test_migration_target_unique_per_repo].

* **Purpose and errors:** the constraint is named `backup_config_target_uniq`; creating a second row with the same engine, stanza and repository number raises an integrity error, while a different repository number is accepted. Each row syncs, alerts and restores on its own, because snapshots, jobs and the 26-hour stale check are all keyed on the configuration, not on the stanza. The 1.2 migration runs before the module update, only drops the old two-column constraint, and sets a NULL repository number to 0, so it is safe to run twice.
