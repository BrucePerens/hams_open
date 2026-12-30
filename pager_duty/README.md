# 📟 Pager Duty & Generalized Monitoring (`pager_duty`)

*Copyright © Bruce Perens K6BP. Licensed under the GNU Affero General Public License v3.0 or later (AGPL-3.0-or-later).*

---

(The module as a whole is described in section 6, "Anchor entries".)

The Pager Duty module is an enterprise-grade Site Reliability Engineering (SRE) suite designed to keep your Odoo infrastructure running smoothly. It provides active monitoring, intelligent alerting, and automated incident management.

## 🌟 What It Does

*   **Active System Monitoring:** Continuously checks the health of web workers, background daemons, databases, network connections, and hardware.
*   **Smart Alerting:** Routes alerts to the right person based on Odoo Calendar schedules, preventing alert fatigue: only High and Critical incidents page the on-call person immediately. Low and Medium incidents are recorded without paging, and page only when the same source repeats often enough to form a trend (see `report_incident` below).
*   **Automated Escalation:** Escalates unacknowledged incidents to the Pager Duty Admin group.
*   **Incident Analytics:** Tracks Mean Time to Acknowledge (MTTA) and Mean Time to Resolve (MTTR).
*   **Helpdesk Integration:** Automatically creates a ticket in the Helpdesk module for every new High or Critical incident, and for every incident created from inbound email.
*   **Multi-Website Support:** Partition monitoring checks and incidents by website to support multi-tenant Odoo deployments. This includes record-level security rules and optimized indices for strict data isolation.

## 🛠️ How to Set It Up

1.  **Dependencies:** Ensure `redis`, `psutil`, `ntplib`, `pymysql`, `psycopg2`, and `ldap3` are installed in your Python environment (plus `mcp` if you run `daemon/pager_mcp_server.py`).
2.  **Installation:** Install the `pager_duty` module from the Odoo Apps menu.
3.  **Daemon Configuration:**
    *   Navigate to **Pager Duty > Monitoring Checks**.
    *   Use the **Push to Daemon (JSON)** and **Pull from Daemon (JSON)** buttons at the top of the list to synchronize the database with the daemon's `pager_config.json`. Push writes every active check to the file. Pull deletes every existing check in the database and re-creates the checks from the file.
    *   Deploy and start the Python daemons located in the `daemon/` directory (see `DEPLOYMENT.md` for systemd service examples). The daemons read `pager_config.json` only when they start, so restart them after a Push.

## 🚀 Key Features and Operations

### Monitoring Checks
Create diverse checks for your infrastructure:

- **HTTP/HTTPS/HTTP3:** Verify website availability and content.
- **PostgreSQL/MySQL:** Ensure database connectivity and performance.
- **System Resources:** Monitor CPU, RAM, and Disk space.
- **Service Status:** Check systemd services and Docker containers. A timer-driven `Type=oneshot` service that is inactive because its last run succeeded counts as healthy; only a failed one does not.
- **Status of a check:** a check that no monitor has ever produced a result for is **Never Run** (not "Passing"), so a monitor that was never installed cannot make the board look healthy. The monitor writes Passing or Failing and the Last Run time after every run, including its first.
- **Failures Before Reporting:** a check is reported only after it has failed that many runs in a row (default 3), and after a failed run the monitor runs it again within about 20 seconds, so a transient failure is cleared quickly and a real one is reported after about a minute. Set 1 to report the first failure.
- **Hard Drive Health:** Proactive SMART (Self-Monitoring, Analysis and Reporting Technology) monitoring.
- **Custom Scripts:** Execute sandboxed Bash or Playwright scripts for synthetic journeys. Only the Playwright, Sandboxed Bash and Sandboxed Arbitrary Executable types run in the sandbox. The "Synthetic Journey (Script)" type runs its command directly inside the monitor daemon, unsandboxed, with a 60-second timeout.

### Incident Management
- **Dashboard:** The Network Operations Center (NOC) Dashboard provides a real-time overview of active and resolved incidents. It is powered by a high-performance PostgreSQL procedure to minimize latency and includes burn-in protection for long-term display (every 60 seconds the whole board drifts by up to 15 pixels in a random direction).
- **Acknowledgement:** Engineers can acknowledge incidents to stop further escalation.
- **Auto-Resolution:** The system automatically resolves incidents when the underlying check returns to a healthy state, which the monitor daemon takes to mean three consecutive passing runs of that check.
- **Escalation:** Unacknowledged incidents are automatically escalated after 15 minutes to ensure attention. A job that runs every 5 minutes notifies the Pager Duty Admin group about every high or critical incident that is still Open 15 minutes after it was created (low and medium incidents are tracked and become a paging "Trend:" incident if they recur; they are not escalated). Each incident is escalated once.

### On-Call Scheduling
Integrates with the Odoo Calendar. Mark calendar events as "Pager Duty Shift" to define the current on-call engineer. The person paged is the event's own user (its `user_id`), not its attendees. When no shift is in force, no on-call notification is sent; the incident still gets its Helpdesk ticket (if its severity qualifies) and is still escalated.

---

### Pagerduty maintenance (planned restarts without a page)

Restarting Odoo, upgrading a module or rebooting makes the monitors see a failure, and the daemon's SMTP fallback and any
site monitor will page for it. Tell them first. A one-file command sets a flag that every pagerduty monitor on the host
reads, with no Odoo, network or database involved (it works when Odoo is down, which is the point):

```
sudo pagerduty-maintenance start --minutes 20 --reason "module upgrade"   # default 20 minutes, at most 120
sudo pagerduty-maintenance end                                            # when done; optional
pagerduty-maintenance status                                              # exit 0 if active, 1 if not
```

- The flag is the file `/etc/pagerduty/maintenance` (change it with the environment variable
  `PAGERDUTY_MAINTENANCE_FILE`). It holds `set_at`, `until`, `reason` and `set_by` as JSON.
- It **expires by itself** at `until`, and `until` is never honoured beyond **2 hours** after `set_at`, so a forgotten flag
  cannot silence paging for long. A malformed or unreadable flag counts as *not* in maintenance: paging stays on.
- **Only root can set or clear it, on purpose**: the file is root-owned, mode 0644, in a root-owned 0755 directory, so an
  unprivileged user or a compromised service account cannot silence paging. `status` needs no privilege.
- While it is active the daemon's SMTP fallback logs at warning and sends no mail, and the monitor neither counts nor reports a failing check (the row still shows `Failing`) and drops log-analyzer anomalies ("Log Analyzer: ..." reports) with a warning in the daemon log [@ANCHOR: pager_duty:log_anomaly_in_maintenance]; after it ends a check that is still failing needs its normal consecutive failures again. hams_shared's `site_monitor.py`
  (the optional host-level monitor) keeps running and logging every check but sends no page and no "recovered" notice,
  and failures during maintenance do not count: after it ends, a check still failing needs the normal consecutive failures
  before it pages. The monitors only read the file (their units run with a read-only `/etc`); `start` and `status` remove an
  expired file.
- Install the command on any host that runs the daemon: `sudo install -m 0755 pager_duty/daemon/pagerduty_maintenance.py
  /usr/local/sbin/pagerduty-maintenance` (it is one stdlib-only Python 3 file) and `sudo install -d -m 0755 /etc/pagerduty`.
  `hams_shared/tools/infrastructure.py` does both on hosts it provisions.
- From a deploy script, around anything that restarts a service:

```
sudo pagerduty-maintenance start --minutes 30 --reason "apt upgrade"
sudo apt-get -y upgrade        # or: docker compose up -d   /   odoo -u my_module ... && systemctl restart odoo
                               # (hand-run odoo -u: use distributed_redis_cache/scripts/odoo_upgrade.py -- it gives the upgrade the service's Redis credentials)
sudo pagerduty-maintenance end
```

# Technical Documentation

<system_role>
**Context:** Technical documentation strictly for Software Engineers, SREs, and Integrators.
</system_role>

## 1. Architecture Overview (CQRS)
The module follows a **Command Query Responsibility Segregation (CQRS)** pattern. Odoo serves as the configuration and reporting plane, while standalone Python daemons handle the high-frequency execution loops.

### Key Components:
*   **Control Plane:** Odoo records (`pager.check`) define what to monitor (exported by `action_push_to_json`, section 6).
*   **Data Plane (Daemons):**
    *   `generalized_monitor.py`: Executes standard checks (HTTP, TCP, SQL, etc.) via a micro-privilege service account. It is designed to "fail fast" if system dependencies are missing (`execute_check`, section 6).
        A missing binary is first requested from Odoo through `rpc_ensure_executable` (12 attempts, 10 seconds apart); if it still cannot be provisioned, the daemon reports a critical "Daemon Boot" incident and exits.

    *   `pager_log_analyzer.py`: Tails system logs for regex matches in real-time. It runs chrooted to `/var/log`, drops all kernel capabilities, and de-escalates to `nobody:adm`. [@ANCHOR: COMM_pd_log_api_i18n]
    *   `pager_smart_spooler.py`: Securely collects hardware health data (SMART).
    *   `pager_synthetic_spooler.py`: Executes sandboxed (Bubblewrap) Playwright/Bash tests. [@ANCHOR: synthetic_i18n]
    *   The two "spoolers" are named for how they hand results over: they run as root (reading SMART data and creating sandboxes need it), write their results to a JSON spool file under `/var/log` (`pager_smart_spool.json`, `pager_synthetic_spool.json`), and `generalized_monitor.py`, which runs as the unprivileged `odoo` user, reads that file. A missing or stale spool file makes the corresponding check fail.
*   **Inter-Process Communication (IPC):** Uses Redis Pub/Sub and Queues for high-speed communication between Odoo workers and background daemons.

### Security & Micro-Privileges:
*   **Zero-Sudo RPC (Remote Procedure Call):** Daemons authenticate via the `pager_service_internal` service account. No `sudo()` is used. All operations utilize `with_user()` for minimum privilege execution. High-privilege RPCs are protected by allow-lists (`rpc_ensure_executable`, section 6).

*   **Config Isolation:** The location of the daemon configuration file is managed through system parameters, isolated by service accounts. [@ANCHOR: generalized_pager_config_path]
    Odoo writes `pager_config.json` into the directory named by the `pager_duty.config_dir` system parameter (default `/opt/hams/etc`) when that directory exists and is writable, and otherwise into `daemon/`. `generalized_monitor.py` looks for it in the order `PAGER_CONFIG_PATH`, then `PAGER_CONFIG_DIR` (default `/opt/hams/etc`), then `daemon/`. `pager_log_analyzer.py` and `pager_synthetic_spooler.py` use the same order (so `PAGER_CONFIG_PATH` works for them too).
*   **Monitor account key and file group.** `hooks.pager_monitor_key_target()` [@ANCHOR: pager_duty:pager_monitor_key_target] returns the monitor's key file and OS group: `/opt/hams/etc/keys/pager_monitor/pager_duty.env` and `hamsd_pager_monitor` where that account exists on the host, else the flat odoo-only file. `register_pager_monitor_key(env)` [@ANCHOR: pager_duty:register_pager_monitor_key] registers it (as the Daemon Key Manager when a group is set; `migrations/1.3` runs it on an installed database), and the exported `pager_config.json` is written `0640` in that group where the account exists (else `0600`).
*   **Sandboxing:** Synthetic checks run inside a strict **Bubblewrap (bwrap)** sandbox with optional network isolation. The default "Loop-back network only" setting starts the sandbox in its own network namespace (`--unshare-net`), cut off from the host's network. "Full network access" omits that flag, so the script can reach the internet and LAN.
*   **Service Accounts:** The module uses `zero_sudo.security.utils` to securely escalate privileges within Odoo's ACL (access control list) framework.
*   **Multi-Website Isolation:** Data is partitioned by `website_id`. The NOC Dashboard, incident reporting, and on-duty scheduling all respect `website_id` for strict multi-tenant isolation.

---

## 2. Developer API & Integration

This section documents all public functions, models, and controllers in the `pager_duty` module and how developers can utilize them.

### `pager.check` (Models)
The core model defining monitoring checks.
*   `rpc_ensure_executable(self, cmd_name)`: Provisions a monitoring binary that the daemon host is missing, restricted to a strict security allow-list (`dig`, `curl`, `systemctl`, and similar). `generalized_monitor.py` calls it at startup for each binary its checks need; a new integration that needs a new binary must be added to that allow-list. For an allow-listed name it asks the `binary_downloader` module (if installed) to provision the binary and returns `{"status": "ok", "path": ...}`; otherwise it returns `{"status": "error", "message": ...}`. Only system administrators, Pager Duty Admins and the Pager Duty service account group may call it (others get an `AccessError`).
*   Certbot readiness check (`check_type = certbot`): every domain in the target is looked up with `dig` ([@ANCHOR: pager_duty:certbot_domain_problem], one query per record type through [@ANCHOR: pager_duty:dig_addresses]). Each failing domain gets its own plain line, up to 10 then "(and N more)": the name does not exist (NXDOMAIN), the name exists but has no A or AAAA record (add one pointing to our IP, or drop the domain), it resolves to another address (both addresses are shown), or the resolver failed or timed out (a DNS server problem, not a missing record). Then the certificate the local web server serves for each domain is checked ([@ANCHOR: pager_duty:served_cert_problem]): fewer than 14 days left (certbot renews at 30) fails the check. The check runs no certbot and reads no certificate files, because the daemon is an unprivileged user and `/etc/letsencrypt` is root-only. A wildcard target such as `*.hams.com` is looked up and checked as `hams-cert-check.hams.com` ([@ANCHOR: pager_duty:certbot_probe_name]), a name the SNI router answers with the wildcard certificate. No target domains means the check passes.
*   TLS on login checks ([@ANCHOR: pager_duty:check_tls_context]): `smtp_dryrun` (STARTTLS or port 465), `imap` on 993 and `pop3` on 995 verify the server's certificate chain and host name, so a self-signed target fails the check; a loopback target (127.0.0.1, ::1, localhost) is not verified. `ftp`, `imap` on 143, `pop3` on 110 and `smtp_dryrun` without STARTTLS still send the password in clear text.
*   Freshness checks (`check_type = freshness`, evaluated by the monitor daemon's `check_freshness()`, [@ANCHOR: pager_duty:check_freshness]): fail when the newest record of a feed, or the last successful run of a timer-driven unit, is older than `max_age_seconds`. A liveness check (systemd `is-active`) passes for a daemon that is running but wedged; this one does not. The `target` names the source: `redis-zset:<key>` (newest score of a sorted set; an empty set fails), `redis-key:<key>` (a stored epoch or ISO time), `file:<path>` (modification time), `unit:<name>.service` (end of the last successful run of a Type=oneshot unit, or several units separated by commas that share the limit; a run in progress longer than the limit fails, a last run that did not succeed fails, and a unit that is not Type=oneshot is refused: use a data source for a daemon). `feed:<name>[,<name>]` (the stamp that a hams.com daemon keeps in the Odoo system parameter `ham_feed.<name>`, written by hams_com `daemons/hams_feed_health.py`, schema version 1: it fails when `last_good` is older than `max_age_seconds`; it says "never reported" when no stamp exists, "no good data yet" when attempts worked but delivered nothing, and "last attempt failed (<exception class>) since <time>" when the daemon's last try failed, and several feeds separated by commas share the limit and are all named in one message; the monitor reads the parameter through its own Odoo client, so a stamp it cannot read or an Odoo that does not answer fails the check). The `ham_feed.*` parameters are readable by every service account under the `ham` prefix rule, so the pager account needs no new right. The message names the source, the age and the limit. The check uses the monitor's `REDIS_*` environment, so it needs no credentials of its own, and it takes part in the normal maintenance and recovery handling: it is not counted while `pagerduty-maintenance` is active and resolves by itself once data flows again.
*   `check_heartbeat_rpc(self, hb_uuid, interval_sec)`: Reports whether the heartbeat check with this UUID received a heartbeat within the last `interval_sec` seconds (returns `True`/`False`). It does not record a heartbeat; the `heartbeat` HTTP endpoint below does that.
*   `action_pull_from_json(self)`: Syncs checks from `pager_config.json` into the database. Often mapped to a UI button. It first deletes every existing check (and, when the file has a `log_analyzer` section, every log file and log pattern) and then re-creates them from the file.
*   `action_push_to_json(self)`: Exports database checks to `pager_config.json` for daemon consumption. Only active checks are written; the file is given mode 0600 because it holds check passwords in plain text.
*   `action_autodiscover(self)`: Scans the system to automatically generate recommended monitoring checks for web services, databases, etc. Checks whose name already exists are skipped, and the JSON file is pushed afterwards.
*   `action_trigger_check(self)`: Does not run the check. It only shows a notice that the external daemon runs checks on its own polling schedule.
*   `_schedule_config_export(self)`: [@ANCHOR: pager_duty:schedule_config_export] Called by `create`, `write` (only when an exported field changes) and `unlink`: queues one post-commit rewrite of `pager_config.json` for the transaction, however many checks changed, so a check deleted any way (a migration, a shell) leaves the daemon's file. A failed export is logged and never raised, and a rolled-back change never reaches the file.
*   `_monitor_group_id()`: [@ANCHOR: pager_duty:monitor_group_id] The gid of the `hamsd_pager_monitor` group, or `None` on a host where it does not exist; the exported `pager_config.json` is group-owned by it (0640) when it does.
*   `update_lets_encrypt_domains(self, domains)`: Sets the target of the first `certbot` (Certbot Readiness) check to the comma-joined `domains`, creating that check if none exists, then pushes the JSON file.

#### Feed freshness (`feed:` target), functions and data

*   `FRESHNESS_SCHEMES` `[@ANCHOR: pager_duty:freshness_schemes]`: the tuple of target schemes `check_freshness()` accepts (`redis-zset`, `redis-key`, `file`, `unit`, `feed`). Next to it: `FEED_PARAM_PREFIX` (`"ham_feed."`), `FEED_NAME_REGEX` (the feed names `hams_feed_health.py` can write: 1 to 64 of `a-z 0-9 _ . -`, first a letter or digit), `FEED_STAMP_VERSION` (1, the only schema read) and `FEED_ERROR_CLASS_REGEX` (what may be shown of a stamp's `error`).
*   `check_freshness(check, now=None, redis_factory=None, client=None)` `[@ANCHOR: pager_duty:check_freshness]`: `client` is the monitor's Odoo client, used only by `feed:`; `execute_check()` passes its own.
*   `_freshness_feed(names, max_age, now, client)` `[@ANCHOR: pager_duty:freshness_feed]`: splits a comma-separated list (an empty entry, or no client, fails), asks `_freshness_one_feed` for each, turns any exception from the Odoo call into a failing message, and returns `(ok, message)`: one feed gives its own line, several give "N of M feeds are stale: ..." or "all M feeds had good data within <limit>".
*   `_freshness_one_feed(name, max_age, now, client)` `[@ANCHOR: pager_duty:freshness_one_feed]`: reads `ham_feed.<name>` with `ir.config_parameter.get_param` and returns `(ok, message)`. A bad name, a value that is not JSON, not a dict, not version 1 or whose `last_good` is neither null nor a finite non-negative number fails as "not a readable stamp". Empty or unset: "never reported". `last_good` null with `ok` false: "last attempt failed (<class>) since <time>; it has never delivered good data"; with `ok` true: "no good data yet". `last_good` older than the limit fails (adding the failed-attempt text when `ok` is false); a `last_good` within the limit passes even when the latest attempt failed, because the limit is the operator's policy. A `last_good` in the future counts as fresh. The stamp's `error` is shown only when it is a plain class name (otherwise "error"), because the stamp is a parameter any service account can write.
*   `_feed_stamp_epoch(value)` `[@ANCHOR: pager_duty:feed_stamp_epoch]`: a stamp time as epoch seconds, or `None` for null, a bool, a string, NaN, infinity, a negative number or one past 2100-01-01 (4102444800; `_feed_clock` cannot print a larger one).
*   `_feed_clock(epoch)` `[@ANCHOR: pager_duty:feed_clock]`: the time as `YYYY-MM-DD HH:MM UTC` for a message.
Tests: `daemon/test_freshness.py` (`FeedSchemeTests`).

### On-Call Scheduling (`calendar.event` extension)
*   `get_current_on_duty_admin(self)`: Retrieves the `res.users` record of the currently active responder based on calendar shifts. It returns the `user_id` of a shift (an event with "Is Pager Duty Shift" set) whose start/stop covers the current time, or `False` when no shift is in force.
    ```python
    on_duty_user = self.env["calendar.event"].get_current_on_duty_admin()
    ```
    When shifts overlap (a hand-over overlap is deliberate, and nothing forbids a double
    booking), the **most recently created** shift is the one that gets paged -- adding a new
    shift is how you override an existing one. A platform-wide shift (no website) and a
    website's own shift are ranked on that same one axis, with no precedence for either.
    (Documented in section 6 as `get_current_on_duty_admin`.)

### `pager.incident` (Models)
Handles the lifecycle of monitoring alerts.
*   `report_incident(self, vals)`: Programmatically reports a new incident. Automatically handles deduplication and rate-limiting.
    ```python
    self.env["pager.incident"].report_incident({
        "source": "Custom Script",
        "severity": "high",
        "description": "Critical failure detected"
    })
    ```
    An incident with no explicit `name` is named after its `source` (the check's name); nothing is called `INC-AUTO`.
    A check that names failing systemd units adds `"units": ["fcc.uls.sync.service"]` (the systemd check and a
    `unit:` freshness check do, `generalized_monitor.CHECK_UNITS`). For a high or critical incident the units are
    reported to the same fingerprints the OnFailure exception report uses (`hams_helpdesk`
    `_report_unit_failures`), so **one failing unit is one ticket** ("Server exception: Daemon failure: <unit>") no
    matter how many checks and exception reports see it. The ticket carries an occurrence count, first and last seen
    and the list of reporters; every repeat counts, at most one ticket write a minute per unit, and a new reporter is
    named at once. The incident links to that ticket and the adapter opens no `[PAGER]` ticket for it. A closed
    or resolved ticket is reopened to New, with a note, when its unit fails again (always), when an exception recurs after a release or after 24 hours quiet (`QUIET_REOPEN`); the reopen pages the assignee like a new ticket, under the same 30 minute notify window (inside the window of an earlier page it is a plain note). If the ticket cannot be
    opened (the hourly new-ticket cap) the adapter still opens its own, so a page is never lost. An instance of a
    template unit (`name@x.service`) is not joined.
    [@ANCHOR: report_incident_rate_limit]
    The two mechanisms work as follows. Rate limit: Redis admits one report per `source` per website every 60 seconds; a report inside that window is dropped and the call returns `False`. Deduplication: if an Open or Acknowledged incident with the same `source` already exists, no new incident is created; its occurrence counters are increased and its id is returned. Otherwise a new incident is created and its id is returned.
    Paging depends on severity. A new `high` or `critical` incident notifies the on-call user at once through the incident's chatter, unless the `pager_duty.helpdesk_model` system parameter is set, in which case that notification is suppressed and the Helpdesk ticket is the page. A `low` or `medium` incident does not page; instead, when that incident's occurrence count within its current 60-minute window reaches 5, a separate `high` incident with source `Trend: <source>` is raised, and that one pages.
*   `action_escalate_unacknowledged(self)`: Checks all unacknowledged incidents and escalates them to administrators if the 15-minute SLA is breached. Automatically invoked by cron (every 5 minutes). It covers high and critical incidents still in the Open state (low and medium ones are tracked for a trend instead, never escalated), posts the escalation to the Pager Duty Admin group members for the incident's website (or to global admins), and marks each incident as escalated so it is escalated only once.
*   `_reopen_recent_ticket(self)` [@ANCHOR: pager_duty:reopen_recent_ticket] (Ticket reuse for a flapping check). **Purpose:** a check that fails again less than 24 hours (`REOPEN_QUIET_HOURS`) after its previous incident was resolved takes that incident's ticket back instead of opening another one, so the on-duty administrator gets no second "Ticket Assigned" email and no second calendar invitation. Called first by `action_generate_helpdesk_ticket()`. It links the new incident to the ticket, sets a resolved or closed ticket to `new` and posts an internal note; **returns** `True` when it did, `False` when there is no such incident (a new ticket opens as always: the first incident of a check is never silenced), the ticket is gone or in `spam`, or the source is a `Trend:` or inbound-mail one. **Tests:** `test_01b_a_check_failing_again_within_a_day_reuses_its_ticket_without_a_notice`.
*   `_repage_if_due(self)` [@ANCHOR: pager_duty:repage_if_due] (Re-paging an unacknowledged incident). **Purpose:** a paging incident that nobody acknowledges keeps a visible trail on its ticket (since 2026-12-03 it sends no email; the first page was the email). `report_incident()` calls it each time the same source reports the same open incident (a monitor on every failing poll, the backup cron every hour). When the incident is `open` (not acknowledged or resolved), is not `low`/`medium`, and `last_paged` is `REPAGE_HOURS` (6) or more ago, it posts "STILL OPEN" with the hours open and the occurrence count as an internal note (`mail.mt_note`, no recipient, so no email) on the incident and on the linked helpdesk ticket, and sets `last_paged` (new field: creation time, then each re-page). **Returns** `True` when it noted, `False` otherwise. A closed or resolved ticket is first set back to `new` (the incident is still being reported; 203 notes landed on closed ticket 116), a ticket in the `spam` stage is left alone. **Errors:** none raised for a missing on-duty user (no recipient) or a missing ticket. **Special concerns:** acknowledging stops it; a resolved incident is never re-paged; it relies on the source reporting again, so a check that stops reporting stops re-paging. Triggered by 2026-10-28 to 11-05 (ticket 116): one page, nine days of silence. **Tests:** `test_06c_an_open_incident_that_keeps_being_reported_pages_again`, `test_06d_report_incident_repages_the_existing_open_incident`, `test_06f_a_repage_reopens_a_closed_ticket_instead_of_nagging_on_it`, `test_06g_a_repage_does_not_touch_a_spam_ticket`.
*   Severity raise in `report_incident()` [@ANCHOR: pager_duty:report_incident_severity_raise]. When the same source reports again at a higher severity than its open incident (the credential-expiry ladder: low at 30 days, critical at 2), the incident takes the higher severity, and when that severity pages (`high`/`critical`) the on-duty administrator is notified at once and `last_paged` is reset. A lower or equal severity changes nothing. Before this, the first silent `low` incident absorbed every later report and a credential about to expire never paged. **Test:** `test_06e_a_higher_severity_report_for_an_open_incident_raises_it_and_pages`.
*   `auto_resolve_incidents(self, source, website_id=None)`: Resolves any active incidents matching the provided source. Call this when a system returns to a healthy state. `generalized_monitor.py` calls it after a check passes three times in a row, using the check name as the source.
*   `action_acknowledge(self)`: Acknowledges the current incident, halting its escalation timer.
*   `get_board_data(self)`: Generates real-time, aggregated JSON metrics for the NOC Dashboard UI.

*   `_joins_unit_tickets(self)`: (section 6) True only when the `pager_duty.helpdesk_model` parameter (default `hams_helpdesk.ticket`) names the stock `hams_helpdesk.ticket`, the one model that carries the per-unit exception tickets; `report_incident()` joins an incident to a unit's ticket only then.
*   `_note_unit_tickets(self, incident, unit_tickets)`: (section 6) Posts an internal note on `incident` listing `#ticket (unit)` for each entry of `unit_tickets`, sorted by unit, saying no separate ticket was opened.

Messages the pager posts on an incident (first page, escalation, "STILL OPEN", recovery) are authored by "Pager Monitor" [@ANCHOR: pager_duty:post_as_monitor] and say which check, what was observed, since when and what it means [@ANCHOR: pager_duty:plain_summary]; a missed push heartbeat is described with the last time one arrived [@ANCHOR: pager_duty:describe_missing_heartbeat]. `_post_as_monitor` posts through the mail service account, so the person or job that triggered the message is not shown as its author. `_plain_summary` names this host, the severity, the source, the first report time in UTC and what was observed (cut to 1000 characters). `_describe_missing_heartbeat` gives nothing when the source is not a heartbeat check, and otherwise also states the expected interval, or that no heartbeat has ever arrived. All three only read records or post a message; none changes an incident's state.

### `pager.incident` Helpdesk adapter (`models/incident_ticket_adapter.py`, an extension of `pager.incident`, not a separate model)
*   `action_generate_helpdesk_ticket(self)`: Converts an existing Pager Duty incident into a Helpdesk ticket, assigning the active on-call responder. Used in automated flows (no button in this module's views calls it).
    [@ANCHOR: COMM_pd_helpdesk_adapter]
    The incident itself remains; the ticket is created in the model named by the `pager_duty.helpdesk_model` system parameter (default `hams_helpdesk.ticket`) and linked back to the incident, and incidents that already have a ticket are skipped. When there is an on-call assignee, a one-hour "Incident Response" calendar event is also created for them. If the ticket model is not installed, a fallback page addressed to the on-call user is posted on the incident's chatter instead. It is called automatically when a `high` or `critical` incident is created, and for every incident created from inbound email. Inbound-email incidents that look like spam or phishing get a ticket in the `spam` stage (when the ticket model has one) and no calendar event.

### `pager.log.search.job` (Models)
*   `rpc_update_state(self, uuid, state, result_payload)`: Updates the async task status of a real-time log search query. `pager_log_analyzer.py` returns its results through a Redis queue, and `generalized_monitor.py` relays them to Odoo by calling this method. Only the `pager_service_internal` service account or an administrator may call it.

### Controllers
Provides HTTP endpoints for daemon-to-Odoo communication.
*   `pager_board(**kw)`: `/pager/board`. Redirects legacy links to the NOC Dashboard client action in the Odoo backend; it does not render HTML itself.
*   `update_domains(domains=None, api_identity=None, **kwargs)`: Receives domain updates for automated SSL tracking (`/api/v1/pager_duty/update_domains`, passed to `update_lets_encrypt_domains`). It is public but requires `api_identity` to match the `pager_duty.domain_api_identity` system parameter; after 10 failed attempts from one IP address within 60 seconds it refuses further attempts until that window expires.
*   `search_logs(file_path, regex_query)`: Initiates a background log search task and returns its `job_id`. Pager Duty Admins only, and only for a file under `/var/log` that is registered as an active log file visible to the caller.
*   `search_logs_poll(job_id)`: Polls for the result of an active log search task. It returns at once with `pending`, `done` (with matches) or an error; the Log Viewer repeats the call once a second, up to 30 times.
*   `get_log_files()`: Retrieves the paths of the active registered log files (Log Analyzer > Target Files) that the calling Pager Duty Admin is allowed to see.
*   `ping(**kw)`: Returns a simple 200 OK for basic Odoo connectivity checks (`GET /api/v1/pager/ping`, body `{"status": "ok"}`).
*   `heartbeat(hb_uuid, **kw)`: HTTP endpoint for daemons to transmit their heartbeats without XML-RPC. A GET or POST to `/api/v1/pager/heartbeat/<uuid>` records the current time as the last heartbeat of the Heartbeat (Push Monitor) check with that UUID, or returns 404 when no check has it.
*   **Unknown-heartbeat limit:** `heartbeat` counts every unknown uuid per network (the /24 of an IPv4 caller, the /48 of an IPv6 one) in Redis through `knowledge.rate_limit.network_hits` [@ANCHOR: pager_duty:heartbeat_miss_limit]. Past 600 misses an hour from one network (`MISSES_PER_HOUR_NETWORK`) the miss answers 429 instead of 404, because each unknown uuid costs a database lookup. A real heartbeat is never counted or refused, so a monitor behind a noisy network keeps reporting. A Redis outage fails open (the plain 404 stays): a dead-man's switch that rejected real heartbeats because the counter was down would raise false alarms, and the worst an outage allows is the unlimited lookups the endpoint allowed before.

---

## 3. Extending the System
To add a new monitoring plugin:
1.  **Model:** Add the type to `check_type` in `pager_check.py`.
2.  **View:** Update `pager_check_views.xml` with relevant fields (visible only for the new type).
3.  **Daemon:** Implement the logic in `execute_check()` within `generalized_monitor.py`. If the check needs an external binary, also map the type to that binary in `verify_and_install_dependencies()` and add the binary to the allow-list in `rpc_ensure_executable()`.
4.  **Test:** Add an isolated test case in `test_generalized_monitor.py`.

---

<stories_and_journeys>
## 4. Architectural Stories & Journeys

*   [Story: Scaling the Watchtower](docs/stories/automated_monitoring_setup.md)
*   [Story: Finding the Needle in the Haystack](docs/stories/log_anomaly_detection.md)
*   [Story: The Midnight Guardian](docs/stories/on_call_alerting.md)
*   [Story: The Data-Driven Post-Mortem](docs/stories/performance_analytics.md)
*   [Journey: Daemon Execution Loop](docs/journeys/daemon_execution_loop.md)
*   [Journey: Escalation Pathway](docs/journeys/escalation_pathway.md)
*   [Journey: Incident Lifecycle](docs/journeys/incident_lifecycle.md)
*   [Journey: Synthetic Monitoring Flow](docs/journeys/synthetic_monitoring_flow.md)
</stories_and_journeys>

---

## 5. Testing & Maintenance
Run module tests using the unified test runner:
```bash
python3 tools/test.py -u pager_duty
```
Daemon tests (for example `test_generalized_monitor.py`, `test_pager_log_analyzer.py`, `test_synthetic_spooler.py`) live in `pager_duty/tests/` with the other tests and run under the same runner; they import the daemon scripts directly. **Do not import Odoo packages in the daemon scripts under `pager_duty/daemon/`** (or in any test placed in that directory); the daemons run outside Odoo.

## 6. Anchor entries

Entries for anchors that the sections above mention only in passing. Paths are relative to `pager_duty/`.

### The `pager_duty` module

The module-level anchor. `pager_duty` (version 1.2, category Ham Radio, AGPL-3) depends on `base`, `mail`, `calendar`, `bus`, `zero_sudo`, `distributed_redis_cache`, `hams_helpdesk`, `website` and `knowledge`; it also uses `binary_downloader` at run time through the manifest's `depends_cycle` entry (not a real Odoo key), because that module depends on this one. Python libraries: `psutil`, `redis`, `mcp`. Its models are `pager.check`, `pager.incident`, the `calendar.event` extension for on-call shifts, `pager.log.file`, `pager.log.pattern` and `pager.log.search.job`; `hooks.py` installs the PostgreSQL board function and registers the daemon keys; the standalone daemons live in `daemon/`. It declares one knowledge article, four security groups (pager admin, pager service, MCP (Model Context Protocol) triage service and incident creator) and the record rules that confine each website and company. No code runs at the anchor; it exists so documents can cite the module as a whole. Related entries: `action_push_to_json`, `report_incident`, `execute_check`.

### `action_push_to_json(self)` [@ANCHOR: generalized_pager_config]

The control-plane half of the architecture: it turns the `pager.check` rows into the daemon's configuration file (`models/pager_check.py`, `@public_rpc`). No arguments. It exports up to 1000 active checks with only the keys that are set (`id`, `name`, `type`, `target`, `interval` always), the log analyzer's active files and patterns, and `odoo_database`. The path is `pager_duty.config_dir` (default `/opt/hams/etc`) when writable, else the `daemon/` directory; the file is created with mode 0600 and fixed to 0600 if it already exists, because it contains check passwords. Returns a client notification: success, or a sticky "Export Failed" with the OS error. It is also run automatically after a commit that changes an exported field (`_schedule_config_export`). The daemon reads the file only at start. Details and field list: `docs/stories/automated_monitoring_setup.md`. Tests: `tests/test_generalized_config.py`.

### `execute_check(check, client=None)` [@ANCHOR: daemon_execute_check]

The data-plane half: `generalized_monitor.py` calls it every cycle for one check dict from the configuration file and gets `(passed, message)`. Arguments: `check` (`dict`, borrowed; `type`, `target` and the type's own keys) and `client` (`OdooClient` or `None`, used by types that ask Odoo, such as the freshness feed check). Returns `(True, "OK")` or `(False, text)`; a synthetic script may prefix the text with `[SEVERITY:<level>] `. Each of the roughly 40 check types has its own branch that catches its own network, subprocess and parse errors, so a failing target returns a message instead of ending the polling thread. Binaries it shells out to are verified at boot (`verify_and_install_dependencies`). It runs as the daemon's own user and holds no lock. Credentials come from the check or from `ENV:` references resolved by `parse_env`. Tests: `tests/test_generalized_monitor.py`. Full entry: `docs/journeys/daemon_execution_loop.md`.

### `report_status(self, passing)` [@ANCHOR: pager_duty:pager_check_report_status]

The monitor's report of a check's latest run (`@public_rpc`, `models/pager_check.py`): sets `status` (`passing` when `passing` is true, else `failing`) and `last_run` (now) on the checks it is called on, and nothing else. The caller must be a system administrator, a `group_pager_admin` member or a `group_pager_service` member, otherwise `AccessError`. It replaces the monitor's generic `pager.check.write`, which let the daemon's key rewrite any field of a check (target, command, password, remediation script); `rpc_exposure.json` no longer lists `write` for `pager_service_internal`. `record_check_status` in `daemon/generalized_monitor.py` sends the old `write` only when Odoo answers HTTP 404 (not yet upgraded): deploy the daemon first, then Odoo. Tests: `test_report_status_sets_only_status_and_last_run`, `test_an_ordinary_member_cannot_report_a_status` and `test_the_monitor_key_cannot_call_the_generic_write_but_can_call_report_status` in `tests/test_rpc_exposure.py`; `daemon/test_record_check_status.py`.

### `feed_stamp(self, name)` [@ANCHOR: pager_duty:pager_check_feed_stamp]

The monitor's read of a feed's freshness stamp (`@public_rpc @api.model`, `models/pager_check.py`): returns the value of the system parameter `ham_feed.<name>`, or `False` when it is not set. `name` (`str`) must match `[a-z0-9][a-z0-9_.-]{0,63}`, otherwise `ValidationError`, so no other parameter can be named. The caller must be a system administrator, a `group_pager_admin` member or a `group_pager_service` member, otherwise `AccessError`. The parameter is read through the zero-sudo config service. It replaces the monitor's old call of `ir.config_parameter.get_param`, which let the daemon's key ask for any parameter (and which no group in this repository or hams_com granted, so the feed check could not have read a stamp). Tests: `test_feed_stamp_reads_only_ham_feed_parameters`, `test_the_monitor_key_cannot_call_get_param_but_can_call_feed_stamp` in `tests/test_rpc_exposure.py`.

### `rpc_ensure_executable(self, cmd_name)` [@ANCHOR: rpc_ensure_executable_security]

The one high-privilege RPC of the module (`@public_rpc @api.model`, `models/pager_check.py`): the daemon asks Odoo to provision a missing monitoring binary. The anchor marks its two guards. Argument: `cmd_name` (`str`). First, the caller must be a system administrator, a `group_pager_admin` member or a `group_pager_service` member, otherwise `AccessError`; a bare `is_service_account` flag is not enough, since every service account in the database has it, including this module's own incident creator. Second, `cmd_name` must be in an allow-list (`dig`, `snmpget`, `pg_dump`, `nginx`, `certbot`, `logrotate`, `curl`, `ping`, `docker`, `systemctl`, `cloudflared`) and contain no `/`. It checks that `binary_downloader` is installed, then calls `binary.manifest.ensure_executable` as `user_binary_downloader_service`. Returns `{"status": "ok", "path": ...}` or `{"status": "error", "message": ...}`; it does not raise for a refusal or a missing manifest entry. May download and install a binary (the side effect). Test: `test_02_rpc_ensure_executable_security` in `tests/test_pager_security.py`.

### `get_current_on_duty_admin(self)` [@ANCHOR: test_pager_notification]

Says who is on call now (`calendar.event`, `@api.private @api.model`, `models/schedule.py`). No arguments; the website comes from the context `website_id` or the current website. It searches events with `is_pager_duty` true whose `start <= now <= stop`, limited to the website or to no website, ordered by `ON_DUTY_SHIFT_ORDER = "create_date desc, id desc"`, and returns the `user_id` of the first one (a `res.users` record) or `False` when no shift covers now. Overlapping shifts are allowed, and the most recently created wins; a global shift and a site shift are ranked on that one axis with no precedence for either, so adding a shift overrides an older one. Read only. Used by `_notify_on_duty`, `_repage_if_due` and the escalation job. Tests: `test_02_zero_sudo_impersonation_and_mail_standard` in `tests/test_incident.py` and `test_02` to `test_06` in `tests/test_schedule_edge_cases.py`.

### `_joins_unit_tickets(self)` [@ANCHOR: pager_duty:joins_unit_tickets]

Decides whether an incident may be tied to a per-unit exception ticket (`@api.model`, `models/incident.py`). No arguments. It reads the system parameter `pager_duty.helpdesk_model` (default `hams_helpdesk.ticket`) as the zero-sudo helper does and returns `True` only when it equals `hams_helpdesk.ticket`, the one model that carries the per-unit tickets; with any other helpdesk model, or with the parameter pointing elsewhere, it returns `False` and the incident gets its own ticket. `report_incident` calls it only when the report names `units` and the severity pages. No writes, no errors. Test: `test_00_unit_tickets_join_only_for_the_stock_helpdesk_ticket` in `tests/test_incident.py`.

### `_note_unit_tickets(self, incident, unit_tickets)` [@ANCHOR: pager_duty:note_unit_tickets]

Leaves a trace on an incident that rides on per-unit tickets (`models/incident.py`). Arguments: `incident` (the new `pager.incident`) and `unit_tickets` (`dict` of unit name to ticket id, as returned by `_report_unit_failures`). It posts an internal note (subtype `mail.mt_note`, so no one is notified) as the mail service account reading "Tracked on the per-unit ticket(s) #id (unit), ..." with the entries sorted by unit, and "no separate ticket was opened". Returns nothing. Called by `report_incident` only after the incident was created with `helpdesk_ticket_id` pointing at the first unit ticket. Test: `test_00b_the_incident_notes_which_unit_tickets_carry_it` in `tests/test_incident.py`.
