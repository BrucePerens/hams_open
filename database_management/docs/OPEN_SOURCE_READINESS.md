# database_management: open-source readiness plan

Goal (Bruce, 2026-12-05): `database_management` is an Open Source Odoo module that works for everyone. It must install and be
useful on a stock Odoo with no hams.com modules, against any PostgreSQL version Odoo supports (13 and later), with the usual
unprivileged Odoo database role. This file is the audit and the order of the fixes. Each fix is its own pull request.

## Audit

| # | Problem | Where | Fix | PR |
|---|---------|-------|-----|----|
| 1 | The HA wizard gives the Patroni superuser the replication password, and the generated config uses `auth-host: md5`, `auth-local: trust` and an md5 PgBouncer. md5 is deprecated and PostgreSQL 14+ defaults to scram-sha-256. | `models/pg_config.py` `action_generate` | Separate superuser and replication passwords; scram-sha-256 in initdb, `pg_hba` and PgBouncer; local socket `trust` only when the admin ticks an opt-in box that names the risk. | HA auth |
| 2 | The tuning wizard defaults to 8 GB / 4 cores, ignores the real host, and needs a superuser: with the normal Odoo role it fails with a database error. | `PgOptimizeWizard` | Pre-fill RAM and cores from the database host where it can be read, pgtune-style formulas, and when the role may not `ALTER SYSTEM` show the exact SQL and `postgresql.conf` lines instead of failing. | tuning |
| 3 | Vacuum shells out to `vacuumdb`, found or downloaded by `binary_downloader`, with a hard-wired `PGUSER=odoo` and a `postgresql-client` package name. Fails where the Odoo role is not called `odoo`, or the client is not installed. | `DatabaseTableStat.action_vacuum_analyze`, manifest `external_dependencies` | Run `VACUUM (ANALYZE)` on an autocommit cursor of Odoo's own connection. No binary, no `PG*` environment. | vacuum |
| 4 | The HA wizard refuses to generate unless `patroni`, `pgbouncer` and `etcd` are installed on the Odoo host, and tries to download them. They run on other machines. | `PgHaWizard._get_executable` | Remove the check; the wizard only writes text. Drop the `binary_downloader` dependency. | vacuum |
| 5 | Bloat alert needs the `pager_duty` module. | manifest, `cron_check_bloat` | Drop the dependency. Report an incident only if `pager.incident` exists; always log a warning. | pager |
| 6 | Depends on `zero_sudo`: `public_rpc`, service-account env, `_ensure_executable`, a service user with `is_service_account`, and tests built on `HamsTransactionCase`. | manifest, both model files, `security.xml`, `rpc_exposure.json`, tests | Drop the dependency. The repository's lint forbids soft imports, so `public_rpc` goes and `rpc_exposure.json` is regenerated with `hams_rpc_guard/exposure_scan.py` (same exposure). The privileged actions check the Database Manager group and use the caller's cursor. The cron user stays a plain, password-less `res.users` (no `is_service_account`). The tests keep the shared Hams test classes (a lint rule), documented in the README: the module runs on stock Odoo, its tests run from a hams_open checkout. | zero_sudo |
| 7 | Hard-coded names: `hams_cluster`, `10.0.0.x` examples, `/var/lib/postgresql/data`, `dbmgt@hams.local`, "Hams.com utilizes Patroni" in a view. | `pg_config.py`, views, security | Neutral defaults; `data_dir` becomes a field; hams text removed. | metadata |
| 8 | Manifest: category "Ham Radio", author is one person, no `website`, a one-line description. | `__manifest__.py` | Category "Administration", author "Bruce Perens K6BP and contributors", website, longer description. `mail` stays (the service user's `notification_type`); `knowledge_docs` stays (stock Odoo ignores unknown keys). | metadata |
| 9 | No install doc: the PostgreSQL requirements (`pg_stat_statements` in `shared_preload_libraries`, rights for `ALTER SYSTEM`, `pg_monitor` for other roles' sessions) are scattered or missing. README and docs speak of PagerDuty, Zero-Sudo and `vacuumdb`. | `README.md`, `docs/`, `static/description` | README "Install and requirements" section; remove the hams-only claims; note what works without which privilege. | metadata |
| 10 | No translations. | module root | User-facing strings already use `_()` and view text; the repository's `generate_pot.py` and Odoo's own exporter produce the template, so no per-module file is added. README says how. | metadata |
| 11 | Tests need hams modules (`zero_sudo.tests.common`, mocks of `_get_service_env`, of `binary_downloader`). | `tests/` | See row 6. Tours stay (need only `web_tour`). | zero_sudo |

## Left as it is

- `rpc_exposure.json`, `@api.private`, and anchor comments are this repository's conventions; stock Odoo ignores them.
- `data/documentation.html` is a plain HTML page; it is read only if a Knowledge-style loader asks for it.
- No new security machinery: auth settings are corrected only.

## Order and pull requests

Plan #3820; HA auth #3821; tuning #3823; pager optional #3824; metadata and install docs #3825; vacuum without `vacuumdb` #3827;
HA wizard without the binary check #3829 (stacked on #3821); drop `zero_sudo`, `binary_downloader` and `pager_duty` from the manifest #3828
(stacked on the HA binary-check, vacuum, pager and metadata PRs, so the dependency list is edited once). Verified on a stock Odoo
addons path holding only this module: it installs. The hams.com explain-doc rows G07 and G09 are updated in a separate hams_com PR.
