# User Journeys: Database Management

## Journey 1: Identifying and Resolving Table Bloat
**Context:** A system administrator notices a slow-down in Odoo and suspects database performance issues.

1. **Dashboard Review:** The administrator opens the "Table Statistics" view `COMM_db_index_stats` and sorts by "Dead %".
2. **Detection:** They identify the `mail_message` table as having 45% bloat.
3. **Remediation:** They select the table and click the **Vacuum Analyze** button `COMM_vacuum_analyze`.
4. **Verification:** The system runs `VACUUM (ANALYZE)` on its own database cursor, outside the ORM transaction.
5. **Observation:** The administrator refreshes the view to see the "Dead %" drop and performance improve.

## Journey 2: Optimizing Database for New Hardware
**Context:** The Odoo instance has been migrated to a larger server with 64GB RAM and 16 CPU cores.

1. **Audit:** The DevOps engineer reviews the current settings in the **PostgreSQL Configuration** view `COMM_db_settings_audit`.

2. **Wizard Activation:** The engineer launches the **PostgreSQL Optimization Wizard** `COMM_pg_optimize_wizard`.
2. **Configuration:** They enter the new RAM and CPU specifications and select "SSD" storage.
3. **Application:** They click "Apply Optimizations", which executes `ALTER SYSTEM` commands for `shared_buffers`, `work_mem`, and other key parameters.
4. **Reload:** The wizard triggers a configuration reload (`pg_reload_conf()`).
5. **Finalization:** The engineer follows the UI notification to restart the PostgreSQL service to apply the core memory changes.

## Journey 3: Scaling with High Availability
**Context:** To ensure 99.9% uptime, the SRE needs to move from a single DB node to a clustered setup.

1. **HA Setup:** The SRE opens the **HA Failover Wizard** `COMM_pg_ha_wizard`.
2. **Parameters:** They input the IP addresses for the primary and secondary nodes.
3. **Generation:** They click "Generate Configuration".
4. **Provisioning:** The system checks for the `etcd`, `patroni`, and `pgbouncer` binaries. If `etcd` is missing, it is automatically downloaded.
5. **Deployment:** The SRE copies the generated YAML and INI templates to their respective nodes to initialize the cluster.

## Journey 4: Terminating Runaway Sessions
**Context:** A developer accidentally ran a query without a proper WHERE clause, locking a critical table.

1. **Activity Monitoring:** The DBA opens the "Active Sessions" dashboard `COMM_db_active_sessions`.
2. **Identification:** They find the PID of the query that has been running for 30 minutes.
3. **Action:** They click the **Terminate Session** button `COMM_db_terminate_backend`.
4. **Verification:** The system sends a `pg_terminate_backend` signal and the session disappears from the list.

## Journey 5: Investigating Slow Queries
**Context:** Users report that the "Order Entry" screen takes 5 seconds to load.

1. **Slow Query Log:** The System Engineer navigates to the **Slow Query Tracking** view `COMM_db_slow_queries`.
2. **Identification:** They find an `UPDATE` query that is called 5,000 times an hour with a high mean execution time.
3. **Analysis:** They use the query text to locate the offending Odoo method and implement batch processing.
4. **Verification:** They clear the stats and monitor the view to ensure the query is no longer a bottleneck.

## Journey 6: Proactive Incident Management
**Context:** An unoptimized module is creating many dead tuples during a mass import.

1. **Background Monitoring:** The DBA Autovacuum Monitor cron `COMM_test_dba_cron` runs every hour. (The [module README](../../README.md) says the alerting cron runs daily; where they differ, treat the README as the later statement.)
2. **Threshold Breach:** The cron detects bloat exceeding 20% on several critical tables. (Per the README, the thresholds are more than 20% dead tuples and more than 10,000 dead tuples in the table.)
3. **Alerting:** The system automatically triggers a PagerDuty incident `COMM_bloat_alert_synergy` (this project's own `pager_duty` module; per the README, one incident of severity medium listing every table over the thresholds).
4. **Response:** The on-call SRE receives the alert and navigates to Odoo to perform a manual Vacuum or investigate the source of the bloat.

## Anchor reference

One entry per anchor named in this document, read from the module code (`models/db_stats.py`, `models/pg_config.py`, `data/`, `views/`, `tests/`). Entries share their text with the other documents of the module, so the same anchor is described the same way everywhere.

### `COMM_db_index_stats` [@ANCHOR: COMM_db_index_stats]

The model `database.index.stat`, the index-health list, backed by the view of `COMM_db_index_stat_init`; global and read-only. Default order `idx_scan asc`, so unused indexes come first.

| Field | Type | Meaning |
|---|---|---|
| `table_name` | Char | Table the index belongs to. |
| `index_name` | Char | Index name. |
| `idx_scan` | Integer | Number of scans that used it since statistics were last reset. |
| `index_size_kb` | Float | Size in kilobytes. |

Unique indexes are excluded because they enforce constraints and cannot simply be dropped. Access: Database Manager group, read only. Tests: `test_04_views` and `test_03_db_index_stats` (which in fact exercises `cron_check_bloat`; to-do: point it at this model).

### `COMM_vacuum_analyze` [@ANCHOR: COMM_vacuum_analyze]

`DatabaseTableStat.action_vacuum_analyze(self)`, the "Vacuum Analyze" button on the table-statistics list. It runs `VACUUM (ANALYZE) <table>` for each selected row that has a `table_name`, on a connection of its own taken out of transaction mode (a vacuum cannot run inside a transaction block). It uses Odoo's own database connection: no `vacuumdb` binary, no password, no `PG*` environment.

| Input | Detail |
|---|---|
| `self` | One or more `database.table.stat` records; rows without a table name are ignored. |

**Returns:** `True` (also when nothing was selected). **Errors:** `UserError` with the database message when a statement fails (for example the role does not own the table). **Safety:** table names are quoted with `psycopg2.sql.Identifier`. Idempotent and safe to repeat. Tests: `test_01_vacuum_analyze`, `test_01c_vacuum_analyze_failure_is_a_user_error`.

### `COMM_db_settings_audit` [@ANCHOR: COMM_db_settings_audit]

The model `database.pg.setting`, the PostgreSQL configuration viewer (menu: PostgreSQL Configuration), backed by the view of `COMM_db_pg_setting_init` over `pg_settings`; global, read-only, default order `category asc, name asc`.

| Field | Type | Meaning |
|---|---|---|
| `name` | Char | Parameter name. |
| `setting` | Char | Current value. |
| `unit` | Char | Unit, if any. |
| `category` | Char | PostgreSQL's settings category. |
| `short_desc` | Char | One-line description. |
| `context` | Char | When it can change (`postmaster` means restart). |
| `pending_restart` | Boolean | True when a changed value waits for a restart. |

It lets an administrator audit values before and after running the optimization wizard. Only the Database Manager group can read it. Tests: `test_03_views` (`COMM_test_pg_config_views`), `test_01_security`.

### `COMM_pg_optimize_wizard` [@ANCHOR: COMM_pg_optimize_wizard]

`PgOptimizeWizard.action_apply_optimizations(self)` on the transient model `pg.optimize.wizard`, which computes PostgreSQL tuning values from the hardware and writes them with `ALTER SYSTEM` when the database role may, and otherwise shows the SQL.

| Field | Type | Meaning |
|---|---|---|
| `ram_gb` | Integer | Server RAM in GB, above 0. Pre-filled from `/proc/meminfo` when PostgreSQL runs on the same machine as Odoo (Unix socket or loopback connection); otherwise a placeholder of 8 that the administrator replaces (see `hardware_note`). |
| `cpu_cores` | Integer | Cores, above 0. Pre-filled from `os.cpu_count()` in the same case; otherwise a placeholder of 4. |
| `storage_type` | Selection | `ssd` (default) or `hdd`. |
| `max_connections` | Integer | Above 0. Pre-filled with the server's current `max_connections`. |
| `state`, `manual_sql`, `manual_conf` | Selection, Text, Text | `manual` once the wizard has shown SQL instead of applying. |

**Formulas:** `shared_buffers` 25% of RAM; `effective_cache_size` 75%; `maintenance_work_mem` 5% capped at 1024 MB; `work_mem` = 25% of RAM / `max_connections`, at least 4 MB; `random_page_cost` 1.1 (ssd) or 4.0; `max_worker_processes` and `max_parallel_workers` = cores; `max_parallel_workers_per_gather` = max(2, cores/2). **Behaviour:** values go through `psycopg2.sql` (`Identifier` and `Literal`) on a separate registry cursor, followed by `pg_reload_conf()`. Before writing, it asks PostgreSQL whether the role may `ALTER SYSTEM` each parameter (`has_parameter_privilege` on PostgreSQL 15 and later, `rolsuper` before) and may call `pg_reload_conf()`. **Returns** a sticky warning notification that `shared_buffers` and `max_connections` need a PostgreSQL restart, or, for every setting the role may not change, re-opens the wizard in the `manual` state with the exact `ALTER SYSTEM SET ...;` statements and the same values as `postgresql.conf` lines (the settings it could change are applied). **Errors:** `UserError` for a non-positive input. Writes `postgresql.auto.conf`, a persistent server-wide change; no superuser is needed, but without the right the wizard only shows the SQL. Tests: `test_01_optimization_wizard`, `test_01b_optimization_wizard_errors`.

### `COMM_pg_optimize_wizard_server_is_local` [@ANCHOR: COMM_pg_optimize_wizard_server_is_local]

`PgOptimizeWizard._server_is_local(self)` is true when PostgreSQL runs on the Odoo machine: `inet_server_addr()` is NULL (Unix socket) or a loopback address. It is the only test of whether the RAM and cores of this machine describe the database server. Tests: `test_01e_optimization_wizard_reads_hardware_of_a_local_server`, `test_01f_optimization_wizard_asks_for_the_hardware_of_a_remote_server`.

### `COMM_pg_optimize_wizard_hardware` [@ANCHOR: COMM_pg_optimize_wizard_hardware]

`PgOptimizeWizard._hardware(self)` returns `(ram_gb, cpu_cores, note)`: the RAM (from `/proc/meminfo`) and `os.cpu_count()` of this machine when `_server_is_local`, else the placeholders 8 and 4 with a note asking for the real values. It fills the form defaults. Tests: `test_01e_optimization_wizard_reads_hardware_of_a_local_server`, `test_01f_optimization_wizard_asks_for_the_hardware_of_a_remote_server`.

### `COMM_pg_optimize_wizard_default_max_connections` [@ANCHOR: COMM_pg_optimize_wizard_default_max_connections]

`PgOptimizeWizard._default_max_connections(self)` returns the server's current `max_connections` as the form default. It takes no argument, reads the setting with `current_setting` on the request's cursor and returns it as an integer, so applying the form unchanged keeps the server's connection limit. It changes nothing; a database error is raised to the caller. Test: `test_01e_optimization_wizard_reads_hardware_of_a_local_server`.

### `COMM_pg_optimize_wizard_compute_settings` [@ANCHOR: COMM_pg_optimize_wizard_compute_settings]

`PgOptimizeWizard._compute_settings(self)` returns the nine setting names with their values (text) for the entered hardware, by the formulas under `COMM_pg_optimize_wizard`, computed from `ram_gb`, `cpu_cores`, `max_connections` and `storage_type`. Memory values carry the `MB` unit. No side effects. Tests: `test_01_optimization_wizard`, `test_01c_optimization_wizard_without_rights_shows_the_sql`.

### `COMM_pg_optimize_wizard_can_alter_system` [@ANCHOR: COMM_pg_optimize_wizard_can_alter_system]

`PgOptimizeWizard._can_alter_system(self, param)` asks PostgreSQL whether the database role may run `ALTER SYSTEM SET` for `param`: `has_parameter_privilege(..., 'ALTER SYSTEM')` on PostgreSQL 15 and later, `rolsuper` before. `param` is the setting's name; the answer is a boolean for the current role, and nothing is changed. Tests: `test_01c_optimization_wizard_without_rights_shows_the_sql`, `test_01d_optimization_wizard_applies_what_the_role_may_and_shows_the_rest`.

### `COMM_pg_optimize_wizard_can_reload` [@ANCHOR: COMM_pg_optimize_wizard_can_reload]

`PgOptimizeWizard._can_reload(self)` asks PostgreSQL, with `has_function_privilege` for the current role, whether it may execute `pg_reload_conf()`, and returns a boolean. It does not reload anything; when the answer is no, the wizard shows the SQL for an administrator. Tests: `test_01c_optimization_wizard_without_rights_shows_the_sql`, `test_01d_optimization_wizard_applies_what_the_role_may_and_shows_the_rest`.

### `COMM_pg_ha_wizard` [@ANCHOR: COMM_pg_ha_wizard]

`PgHaWizard.action_generate(self)` on the transient model `pg.ha.wizard`, the High Availability orchestrator. It only produces text for the operator to copy; it deploys nothing. Every generated login method is `scram-sha-256` (initdb `auth-host` and `auth-local`, `pg_hba`, PgBouncer `auth_type`), valid for every PostgreSQL version Odoo supports; the local socket uses `trust` only when the administrator ticks `local_trust`. The superuser and the replication role have different passwords.

| Field | Type | Meaning |
|---|---|---|
| `cluster_name` | Char | Patroni scope, default `pg_cluster`. |
| `primary_ip`, `secondary_ip` | Char | Node addresses, defaults 10.0.0.1 and 10.0.0.2. |
| `etcd_hosts` | Char | Comma-separated `host:port`, default `etcd:2379`. |
| `replication_user`, `superuser_user` | Char | Defaults `replicator`, `postgres`. |
| `replication_pass` | Char | Default `secrets.token_urlsafe(24)`; the password of the replication role only. |
| `superuser_pass` | Char | Default `secrets.token_urlsafe(24)`, separate from `replication_pass` (the wizard refuses equal values). |
| `local_trust` | Boolean | Default off. Off: initdb and `pg_hba` use `scram-sha-256` for the local socket as well. On: `trust` for the local socket only; network logins stay `scram-sha-256`. |
| `state` | Selection | `input` then `generated`. |
| `patroni_primary`, `patroni_secondary`, `pgbouncer_ini` | Text | Outputs, read-only. |

**Steps:** `_validate_inputs()` (`COMM_pg_ha_wizard_validate_inputs`), then it fills the three outputs (node1 includes an `initdb` bootstrap section; PgBouncer listens on 6432 in transaction pool mode) and sets `state = generated`. **Returns** an `ir.actions.act_window` reopening the wizard. **Errors:** `UserError` from validation. The outputs contain the replication password in clear text, so they are shown only to Database Managers. Tests: `test_02_ha_wizard`, `test_02a_ha_wizard_password_not_predictable`, the `test_tdd_pg_config_yaml_injection*` set.

### `COMM_db_active_sessions` [@ANCHOR: COMM_db_active_sessions]

The model `database.activity`, the list of other PostgreSQL sessions in this database, backed by the view of `COMM_db_activity_init`; global and read-only. Default order `duration desc`.

| Field | Type | Meaning |
|---|---|---|
| `pid` | Integer | Backend process id (also the record id). |
| `usename` | Char | Database user. |
| `state` | Char | `active`, `idle`, `idle in transaction`, and so on. |
| `query` | Text | Current or most recent query text. |
| `duration` | Float | Seconds since `query_start`. |

The Odoo session itself is excluded. Its button `action_terminate_backend` is `COMM_db_terminate_backend`. Only the Database Manager group can read it. Tests: `test_04_views`, `test_03_terminate_backend`.

### `COMM_db_terminate_backend` [@ANCHOR: COMM_db_terminate_backend]

`DatabaseActivity.action_terminate_backend(self)`, the "Terminate Session" button. It collects the `pid` of every selected row, checks the Database Manager group (`_dba_cursor`) and, on the caller's cursor, runs one statement, `SELECT pg_terminate_backend(pid) FROM unnest(%s) AS pid`, with the pid list as a bound array (one round trip for any number of sessions). **Returns** `True`, also when the list is empty. Errors from the database propagate. The statement runs with the PostgreSQL rights of Odoo's database role. A terminated client loses its transaction. Not undoable. Tests: `test_03_terminate_backend`.

### `COMM_db_slow_queries` [@ANCHOR: COMM_db_slow_queries]

The model `database.query.stat`, the slow-query list (APM). Read-only, backed by the view of `COMM_db_query_stat_init` over `pg_stat_statements` for the current database; global across companies. Default order `total_time desc`.

| Field | Type | Meaning |
|---|---|---|
| `query` | Text | Normalised SQL text. |
| `calls` | Integer | Execution count. |
| `total_time` | Float | Total execution time, milliseconds (`total_exec_time`). |
| `mean_time` | Float | Mean execution time, milliseconds. |

Without the extension the view holds one placeholder row whose `query` explains the missing setup. **Buttons:** `action_install_extension` (`COMM_db_install_extension`), `action_reset_stats` (`COMM_db_reset_stats`) and `action_explain_query` (`COMM_db_explain_query`). Access: Database Manager group, read only. Tests: `test_04_views`, `test_06_query_stats_ops`.

### `COMM_test_dba_cron` [@ANCHOR: COMM_test_dba_cron]

Test id for the scheduled bloat check and the stat models. `test_02_bloat_cron` checks the job runs as the superuser (no service account) and triggers the cron record `database_management.cron_check_bloat` (job "DBA: Check Autovacuum Bloat", model `database.table.stat`, run as `user_database_management_service`, daily, code `model.cron_check_bloat()`, with the manager group named on the job so Odoo allows the action). The same anchor is cited by `data/cron.xml` as the audit-ignore justification and on the replication and index-advisor models. Failure means the cron record or `cron_check_bloat` no longer runs. See `COMM_bloat_alert_synergy`.

### `COMM_bloat_alert_pager_env` [@ANCHOR: COMM_bloat_alert_pager_env]

`DatabaseTableStat._pager_env(self)` returns the environment to open the bloat incident with, or `None` when no `pager.incident` model is installed (then `cron_check_bloat` only logs). Where `zero_sudo` is installed it returns the `pager_duty` service account's environment, otherwise the current one. Tests: `test_02c_bloat_without_a_pager_module_is_logged_not_reported`, `test_02d_pager_env_is_none_when_no_incident_model_exists`.

### `COMM_db_dba_cursor` [@ANCHOR: COMM_db_dba_cursor]

`_dba_cursor(model)` (module function) is the one gate of the actions that change server state (`action_terminate_backend`, `action_reset_stats`, `action_explain_query`). It raises `AccessError` unless the caller is in `group_database_management_manager` (or the environment is the superuser), and returns the caller's cursor. It replaces the service-account environment of earlier versions. Test: `test_04_privileged_actions_need_the_database_manager_group`.

### `COMM_bloat_alert_synergy` [@ANCHOR: COMM_bloat_alert_synergy]

`DatabaseTableStat.cron_check_bloat(self)` (`@api.private`, `@api.model`), run once a day by the cron "DBA: Check Autovacuum Bloat". It searches `database.table.stat` for tables with `dead_percent > 20` and `dead_tuples > 10000` (at most 1000 rows). If any exist it opens one incident through `pager.incident.report_incident` (the project's own `pager_duty` module) with source "DBA Autovacuum Monitor", severity `medium` and a description listing each table with its dead percentage and asking for a manual Vacuum Analyze. **Returns** nothing. **Errors:** `AccessError` and `UserError` from the pager service are logged as warnings and swallowed, so a misconfigured pager never fails the cron. Where the optional `zero_sudo` module exists, the incident is opened through its `pager_duty` service account; otherwise through the current environment. Repeated runs open a new incident each day while the bloat persists. The incident is opened only when a `pager.incident` model exists (the optional `pager_duty` module, which is no longer a dependency); otherwise the same description is logged as a warning, which is the alert. Test: `test_02c_bloat_without_a_pager_module_is_logged_not_reported`, `test_02d_pager_env_is_none_when_no_incident_model_exists`. Tests: `test_02b_bloat_alert_synergy` and `COMM_test_dba_cron`.
