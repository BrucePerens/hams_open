# Database Management (`database_management`)

*Copyright © Bruce Perens K6BP. Licensed under the GNU Affero General Public License v3.0 or later (AGPL-3.0-or-later).*

The `database_management` module provides a comprehensive suite of Database Administration (DBA) and Application Performance Monitoring (APM) tools directly within the Odoo interface. It is designed to empower Site Reliability Engineers (SREs) and administrators with the ability to monitor, tune, and scale the PostgreSQL database without requiring shell access.

---

## Install and requirements

*   **Odoo:** 19.0. The module needs only `base`, `mail` (for the service user's notification setting) and `web_tour` (the UI tours); it works on a stock Odoo with no other add-on. Copy the `database_management` folder into an addons path and install it from Apps. The views are shown to the **Database Manager** group, which Settings (`base.group_system`) implies.
*   **PostgreSQL:** 13 or later. Every generated setting and statement is valid on all of them.
*   **What each tool needs from the database role Odoo connects as** (the normal role is not a superuser; nothing here requires one):
    *   Table, index, activity (your own database), replication and settings views: nothing extra. To see other roles' query text in the activity view the role needs `pg_read_all_stats` (or `pg_monitor`).
    *   Vacuum Analyze: the role must own the tables, which it does for Odoo's own.
    *   Slow queries: `pg_stat_statements` must be in `shared_preload_libraries` in `postgresql.conf` (restart PostgreSQL), and the role must be allowed `CREATE EXTENSION pg_stat_statements` (once, by a superuser) and, for Reset, `pg_stat_statements_reset`.
    *   Terminate session: the role may only end its own sessions unless it has `pg_signal_backend`.
    *   Optimization Wizard: `ALTER SYSTEM` is a superuser right (PostgreSQL 15 and later can grant it per setting with `GRANT ALTER SYSTEM ON PARAMETER ...`). Without it the wizard shows the exact SQL and `postgresql.conf` lines for an administrator to apply; it also needs `pg_reload_conf()` rights to reload, and says so when it does not have them.
    *   HA wizard: none; it only writes text.
*   **Optional modules:** with the `pager_duty` module installed, the daily bloat check also opens an incident there; without one it logs a warning. With `knowledge`, a loader that reads the `knowledge_docs` manifest key can publish the guide; stock Odoo ignores the key.
*   **Translations:** user-facing text in the Python and the views is marked for translation. Export a template with Settings > Translations > Export Translation (module `database_management`) and put the translated file in `i18n/<lang>.po`.

---

## 🚀 Key Features

*   **Stat Tracking:** Real-time visibility into table bloat, index usage, and cache hit ratios.
*   **Slow Query Monitoring (APM):** Identifies the most resource-intensive SQL queries using `pg_stat_statements`.
*   **Active Session Management:** View and terminate runaway database sessions using batch operations for improved performance.
*   **Slow Query Explain:** Generate `EXPLAIN (ANALYZE, BUFFERS)` plans for slow queries to diagnose performance bottlenecks.
*   **Index Advisor:** Recommends potentially missing indexes based on sequential scan statistics and table size. It lists candidate tables (more than 100 sequential scans and larger than 10 MB); it does not propose specific index definitions.
*   **Replication Monitoring:** Real-time tracking of PostgreSQL replication lag and status across the cluster.
*   **Performance Tuning Wizard:** Automatically calculates optimal PostgreSQL parameters based on hardware specifications and applies them via `ALTER SYSTEM`.
*   **High Availability Orchestrator:** Generates production-ready configurations for a two-node cluster: a Patroni YAML file for each node (pointing at your existing etcd hosts) and a PgBouncer INI file. It displays them for copying; it does not deploy anything, and it does not generate etcd's own configuration.
*   **Automated Alerts:** Logs a warning, and opens an incident in the optional `pager_duty` Odoo module when that is installed (not the commercial service of that name), when table bloat exceeds critical thresholds. A daily cron job opens one incident (severity medium) listing every table with more than 20% dead tuples and more than 10,000 dead tuples.

---

## 🛠 Architecture & Security

### Privileges
Session termination (`pg_terminate_backend`), query-statistics reset (`pg_stat_statements_reset`) and Explain are available only to the Database Manager group (`group_database_management_manager`, implied by Settings); the code checks the group before using the database cursor (`_dba_cursor`). They run on the caller's own cursor with the PostgreSQL rights of Odoo's database role. The Optimization Wizard's `ALTER SYSTEM` statements and Vacuum run on a connection of their own. The bloat cron runs as the module's own password-less user, `user_database_management_service` (Database Manager group only; nobody can log in as it). The module needs no add-on other than `base`, `mail` and `web_tour`.

### Multi-Tenant & Global Awareness
Models in this module are designed to be **logically global**. Since they monitor PostgreSQL system statistics (such as `pg_stat_user_tables`, `pg_stat_statements`, and `pg_stat_replication`), the data they provide represents the aggregate state of the whole current database (and, for replication, of the whole PostgreSQL server), not of any one Odoo company. In multi-tenant environments where multiple Odoo companies share a single database, these statistics correctly reflect the performance and health of the shared infrastructure.

### Security Hardening
*   **SQL Injection Prevention:** The Optimization Wizard builds its `ALTER SYSTEM` statements with the `psycopg2.sql` library (`sql.Identifier` for the parameter name, `sql.Literal` for the value). Other runtime values are passed as bound query parameters; Explain passes the query text as a parameter to the `dba_explain_query()` database function and accepts only `SELECT` and `WITH` queries. `COMM_pg_optimize_wizard`

*   **Input Validation:** The HA wizard parses node IP addresses with Python's `ipaddress` module, requires cluster and user names to match `^[a-zA-Z0-9_]+$`, requires etcd hosts as comma-separated `host:port` pairs, and requires a replication password of at least 8 characters with no characters that would break the generated YAML; the password is written as a double-quoted scalar so a number-like one (`00123456`) stays the string the operator was shown. `COMM_pg_ha_wizard`

*   **Access Control:** Model access rights are granted to the `database_management.group_database_management_manager` group ("Database Manager", listed under the "Database Management" privilege). Odoo's `base.group_system` (Settings) implies that group, and the **Database & SRE** menu is shown only to `base.group_system`.

### Components
*   **Stat Views:** Native PostgreSQL statistics are exposed via Odoo models (`database.table.stat`, `database.index.stat`, `database.query.stat`, `database.activity`, `database.replication.stat`, `database.index.advisor`, `database.pg.setting`) using PostgreSQL views. `COMM_db_index_stats`

*   **Vacuum Automation:** Manual `VACUUM (ANALYZE)` runs on a separate autocommit cursor of Odoo's own connection, outside Odoo's transaction block. `COMM_vacuum_analyze`

*   **Configuration Management:** The Optimization Wizard `COMM_pg_optimize_wizard` writes to `postgresql.auto.conf` and reloads the configuration.

---

## 📦 External Dependencies

None on the Odoo host. Vacuum runs through Odoo's own database connection. Patroni, PgBouncer and etcd are installed on the database hosts by the administrator; the High Availability wizard only writes text for them.

---

## 📚 Documentation & Help

User-facing documentation is in `data/documentation.html`. Where a Knowledge-style module is installed that reads the `knowledge_docs` manifest key (hams.com's `zero_sudo` does), it is published as an article; stock Odoo ignores the key.
*   **Guide:** `Database Management Guide` (installed from `data/documentation.html`).

---

## 🧪 Testing & Verification

The module includes an exhaustive test suite covering standard and integration scenarios. The module itself runs on a stock Odoo; its tests inherit the shared `HamsTransactionCase` / `HamsHttpCase` classes of this repository's `zero_sudo` add-on (a lint rule here), so run them from a hams_open checkout:
*   **Standard Tests:** Verify model logic, view rendering, and security constraints. `COMM_test_dba_view`

*   **Integration Tests:** Check the generated VACUUM statements and HA configuration generation. `COMM_test_dba_cron`

*   **Security Tests:** Verify that only authorized users can access sensitive DBA tools and that standard users are isolated. `COMM_test_db_security`

*   **UI Tours:** Automated browser tours verify the end-to-end user journeys for bloat management and slow query analysis. `COMM_test_db_bloat_tour`

---

## 🔄 Semantic Anchors (Internal Reference)

*   `COMM_db_index_stats`: Stats collection for tables and indexes.

*   `COMM_db_terminate_backend`: Logic for killing active sessions.

*   `COMM_vacuum_analyze`: Vacuum on its own cursor.

*   `COMM_pg_optimize_wizard`: Hardware-based tuning calculations.

*   `COMM_pg_ha_wizard`: HA cluster configuration generation.

*   `COMM_db_slow_queries`: APM tracking via `pg_stat_statements`.

*   `COMM_db_replication_stats`: Replication lag monitoring.

*   `COMM_bloat_alert_synergy`: PagerDuty integration logic.

*   `COMM_db_doc_injection`: Documentation bootstrap verification.

## Anchor reference

One entry per anchor named in this document, read from the module code (`models/db_stats.py`, `models/pg_config.py`, `data/`, `views/`, `tests/`). Entries share their text with the other documents of the module, so the same anchor is described the same way everywhere.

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

### `COMM_vacuum_analyze` [@ANCHOR: COMM_vacuum_analyze]

`DatabaseTableStat.action_vacuum_analyze(self)`, the "Vacuum Analyze" button on the table-statistics list. It runs `VACUUM (ANALYZE) <table>` for each selected row that has a `table_name`, on a connection of its own taken out of transaction mode (a vacuum cannot run inside a transaction block). It uses Odoo's own database connection: no `vacuumdb` binary, no password, no `PG*` environment.

| Input | Detail |
|---|---|
| `self` | One or more `database.table.stat` records; rows without a table name are ignored. |

**Returns:** `True` (also when nothing was selected). **Errors:** `UserError` with the database message when a statement fails (for example the role does not own the table). **Safety:** table names are quoted with `psycopg2.sql.Identifier`. Idempotent and safe to repeat. Tests: `test_01_vacuum_analyze`, `test_01c_vacuum_analyze_failure_is_a_user_error`.

### `COMM_db_index_stats` [@ANCHOR: COMM_db_index_stats]

The model `database.index.stat`, the index-health list, backed by the view of `COMM_db_index_stat_init`; global and read-only. Default order `idx_scan asc`, so unused indexes come first.

| Field | Type | Meaning |
|---|---|---|
| `table_name` | Char | Table the index belongs to. |
| `index_name` | Char | Index name. |
| `idx_scan` | Integer | Number of scans that used it since statistics were last reset. |
| `index_size_kb` | Float | Size in kilobytes. |

Unique indexes are excluded because they enforce constraints and cannot simply be dropped. Access: Database Manager group, read only. Tests: `test_04_views` and `test_03_db_index_stats` (which in fact exercises `cron_check_bloat`; to-do: point it at this model).

### `COMM_test_dba_view` [@ANCHOR: COMM_test_dba_view]

Test id for the statistics views. `test_04_views` in `tests/test_db_management.py` calls `get_view(view_type="list")` on `database.table.stat`, `database.query.stat`, `database.activity`, `database.index.stat`, `database.replication.stat` and `database.index.advisor`, and `get_view(view_type="form")` on `pg.explain.wizard`, asserting that each compiled arch contains a known field. That proves the views in `views/db_stats_views.xml` compile against the models; they cite this anchor as their audit-ignore reason. It does not read rows. The model `database.table.stat` (`COMM_db_security_prefetch`) cites it too. Failure means a view or a field name changed.

### `COMM_test_dba_cron` [@ANCHOR: COMM_test_dba_cron]

Test id for the scheduled bloat check and the stat models. `test_02_bloat_cron` checks the job runs as the superuser (no service account) and triggers the cron record `database_management.cron_check_bloat` (job "DBA: Check Autovacuum Bloat", model `database.table.stat`, run as `user_database_management_service`, daily, code `model.cron_check_bloat()`, with the manager group named on the job so Odoo allows the action). The same anchor is cited by `data/cron.xml` as the audit-ignore justification and on the replication and index-advisor models. Failure means the cron record or `cron_check_bloat` no longer runs. See `COMM_bloat_alert_synergy`.

### `COMM_test_db_security` [@ANCHOR: COMM_test_db_security]

Test id for access control. `tests/test_db_security.py` creates standard, website, ham, SWL (shortwave listener) and public personas and asserts that each gets `AccessError` reading `database.table.stat` and `database.pg.setting` or creating `pg.optimize.wizard` and `pg.ha.wizard` records (`test_01_security`); that every access row of the seven view-backed models has write, create and unlink switched off (`test_02_view_models_readonly`); and that the administrator can read the views and create the wizards (`test_03_admin_success`). This id has no separate tag in the code; the test method cites `COMM_db_security_prefetch`. Unknown whether a test method should carry this id directly (to-do).

### `COMM_test_db_bloat_tour` [@ANCHOR: COMM_test_db_bloat_tour]

Test id for the browser tour `db_management_bloat_tour` (`static/src/tours/db_bloat_tour.js`), started by `test_01_db_bloat_tour` in `tests/test_tours.py`. The tour opens the Apps menu, picks "Database & SRE", waits for the table-statistics list, selects the first row, clicks "Vacuum Analyze Selected" and waits for it to finish. It needs a browser and a populated `pg_stat_user_tables`, so it is slow. A sibling tour, `db_management_slow_query_tour`, is started by `test_02_db_slow_query_tour` (anchor `COMM_test_db_slow_query_tour`). Failure means the menu, the list or the vacuum button changed.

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

### `COMM_db_replication_stats` [@ANCHOR: COMM_db_replication_stats]

The model `database.replication.stat`, the replication monitor, backed by the view of `COMM_db_replication_stat_init` over `pg_stat_replication`. It is empty on a server with no standby connected. Read-only, global to the cluster, readable by the Database Manager group only.

| Field | Type | Meaning |
|---|---|---|
| `usename`, `application_name`, `client_addr` | Char | Standby's role, name and address. |
| `state`, `sync_state` | Char | Streaming state and synchronous status. |
| `sent_lsn`, `write_lsn`, `flush_lsn`, `replay_lsn` | Char | Write-ahead-log positions cast to text. |
| `write_lag`, `flush_lag`, `replay_lag` | Char | Lag intervals cast to text. |
| `sync_priority` | Integer | Priority for synchronous replication. |

Tests: `test_04_views`, `COMM_test_dba_cron`.

The buttons the views call over RPC carry `@public_rpc` from `models/rpc_mark.py` [@ANCHOR: database_management:public_rpc]: the same mark as `zero_sudo.public_rpc`, defined locally so the module runs on a stock Odoo.

### `COMM_bloat_alert_synergy` [@ANCHOR: COMM_bloat_alert_synergy]

`DatabaseTableStat.cron_check_bloat(self)` (`@api.private`, `@api.model`), run once a day by the cron "DBA: Check Autovacuum Bloat". It searches `database.table.stat` for tables with `dead_percent > 20` and `dead_tuples > 10000` (at most 1000 rows). If any exist it opens one incident through `pager.incident.report_incident` (the project's own `pager_duty` module) with source "DBA Autovacuum Monitor", severity `medium` and a description listing each table with its dead percentage and asking for a manual Vacuum Analyze. **Returns** nothing. **Errors:** `AccessError` and `UserError` from the pager service are logged as warnings and swallowed, so a misconfigured pager never fails the cron. Where the optional `zero_sudo` module exists, the incident is opened through its `pager_duty` service account; otherwise through the current environment. Repeated runs open a new incident each day while the bloat persists. The incident is opened only when a `pager.incident` model exists (the optional `pager_duty` module, which is no longer a dependency); otherwise the same description is logged as a warning, which is the alert. Test: `test_02c_bloat_without_a_pager_module_is_logged_not_reported`, `test_02d_pager_env_is_none_when_no_incident_model_exists`. Tests: `test_02b_bloat_alert_synergy` and `COMM_test_dba_cron`.

### `COMM_bloat_alert_pager_env` [@ANCHOR: COMM_bloat_alert_pager_env]

`DatabaseTableStat._pager_env(self)` returns the environment to open the bloat incident with, or `None` when no `pager.incident` model is installed (then `cron_check_bloat` only logs). Where `zero_sudo` is installed it returns the `pager_duty` service account's environment, otherwise the current one. Tests: `test_02c_bloat_without_a_pager_module_is_logged_not_reported`, `test_02d_pager_env_is_none_when_no_incident_model_exists`.

### `COMM_db_dba_cursor` [@ANCHOR: COMM_db_dba_cursor]

`_dba_cursor(model)` (module function) is the one gate of the actions that change server state (`action_terminate_backend`, `action_reset_stats`, `action_explain_query`). It raises `AccessError` unless the caller is in `group_database_management_manager` (or the environment is the superuser), and returns the caller's cursor. It replaces the service-account environment of earlier versions. Test: `test_04_privileged_actions_need_the_database_manager_group`.

### `COMM_db_doc_injection` [@ANCHOR: COMM_db_doc_injection]

Documentation bootstrap. `__manifest__.py` lists `knowledge_docs` with one entry, "Database Management Guide" (`data/documentation.html`, icon, category `workspace`). When the Knowledge module is installed, a loader such as hams.com's `zero_sudo` knowledge-doc bootstrap reads that key (stock Odoo ignores it) and creates or updates the article, so this module has no code of its own for it and uses no elevated privilege. The HTML file itself carries the other anchors of the module as comments, one section per feature (bloat alerts, vacuum, index advisor, index stats, slow queries and explain, active sessions, replication, tuning, high availability). Test: `test_08_doc_injection`, which only checks that the file opens (to-do: assert the article exists once Knowledge is present).
