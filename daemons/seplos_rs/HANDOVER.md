# seplos_rs handover (2026-12-07)

## What this is

A Rust rewrite of `BrucePerens/seplos_c`, for the Raspberry Pi that goes to Macdoel, California next week. That Pi is a
bulk relay for a receiver serving up to 200 users, powered from a solar system. `seplos_rs` talks to the SEPLOS BMS
(protocol 2.0, ASCII over RS-485), decides whether the battery is in an **emergency**, and runs hook programs when that
changes. The old C status printer and its text/HTML/JSON output were dropped on purpose. The C repo is untouched.

License: AGPL-3.0-or-later (SPDX header on every source file). Code is in `daemons/seplos_rs/`; `README.md` there is the
user documentation.

## Rules as built

* **Battery reason.** Enters below 40% charge (any clock; raised from 30% on 2026-12-23 so the site is cut earlier, before the Trophy bank's BMS low-voltage cut would need a manual reset). With a trusted clock it also enters when the panels do not carry the load: in useful daylight (>= 15 degrees), battery below 90%, the net current below `-discharge_enter_amps` (1.0 A) at *every* poll for `daylight_confirm_secs` (1800 s; `Controller::discharge_since`, any non-discharge poll, missing reading, dusk, or an emergency resets it; `left_emergency` resets it too, so the count starts only with the loads back on). Rationale (incident 2026-12-19 17:55Z): the old single-reading test (`!charging`, current <= 0.5 A) flapped the site hourly under clouds, because net current (solar minus ~1.7 A load) dips around zero; history showed +1..+6 A at 5-minute samples. With the confirmation no dwell is needed (`charge_dwell` now only holds off adopting a still-active target after a failed backstop end); a weak-sun morning (exit, loads back, net discharge) re-enters no sooner than 30 minutes after the exit. Residual limit: a marginal array (solar roughly equal to the load minus 1 A) could cycle exit (10 min hold) / re-enter (30 min), at most about once per 40 minutes. It ends at 50% charge or more, and with a trusted clock only when also full (>= 90%) or charging (charging proves the sun; no elevation needed), all holding without a break for `exit_hold` (10 min). With an untrusted clock (degraded mode) the sun is unknowable, so only the charge counts (in below 40%, out at 50% or more; an untrusted clock is no longer an emergency by itself).
* **Starlink reason.** Exists only when the network relay is configured (`NETWORK_CHANNELS` in `--loads-conf`, default `/etc/seplos_rs/loads.conf`, is set and not `TBD`); otherwise the dish cannot be cut, the emergency would only stop the relay, and the daemon logs once that the reason is off. Then: no successful internet check for 15 minutes (`--starlink-down-secs`). Checks run every `--net-check-interval` (60 s) while the network is up: a TCP connect to any of `--net-target host:port` (default `hams.com:443`, `1.1.1.1:443`, `8.8.8.8:443`, `9.9.9.9:443`; any one answering is up, so hams.com being down alone cannot cause an emergency). A freshly powered dish needs 10 minutes (`warmup_secs`) before it counts: the 15-minute countdown starts after that, also after a daemon restart and after an `emergency_end`. Emergency mode powers the dish off (`hooks/emergency_start` calls `network_power off`), so only a **test window** can clear this reason: in a **Starlink-only** emergency (never while the battery reason holds), every `--starlink-test-interval` (3 h, counted from the last time the emergency began) while charging in daylight (degraded clock: charge >= 40%), `emergency_end` runs (network on, normal mode) for `--starlink-test-window` (15 min). If the internet answers the daemon stays out; at the window's end it probes once more and, only if that fails too, `emergency_start` runs again. A charge of 30% or less during a window cuts it short.
* The emergency ends only when **no** reason holds: a charging battery cannot end a Starlink emergency, and Starlink coming back cannot end a battery one.
* **Reconcile.** Every `--reconcile-interval` (1 h, and at the first tick after a start) the daemon asks `systemctl is-active --emergency-target` (`hams-emergency.target`; exit 0 active, 3 inactive, anything else is "cannot tell"). A system in the emergency that the daemon thinks normal (restart, failed hook) is adopted: it ends at once if no reason holds, otherwise `emergency_start` runs again (a restart switched the dish on). An emergency the daemon believes in but the system is not in (a failed start), or one that cannot be checked, is dropped and `emergency_end` runs so a half-done start can never leave the dish off. No state file is kept for this: the target is the truth.
* **Hooks that fail.** `run_hook` reports success or failure (non-zero exit, could not run, or killed after `--hook-timeout`, default 120 s, through the child handle) and the controller runs a failed hook again after 60 s while it still applies. `emergency_start` cuts the network only if `hams-emergency-start` succeeded; `network_power` tries each relay channel three times and exits non-zero if one still fails, and `emergency_end` always runs all its steps, exiting non-zero if the network or the end failed. `seplos_rs.service` runs `network_power on` before the daemon starts (prefer Starlink on), and an emergency still in force cuts the dish again on adoption. Residual risk: a relay that is permanently dead is retried once a minute forever.
* **Cannot decide, prefer Starlink on.** No BMS reading for an hour drops the battery reason; an emergency target that cannot be queried is treated as not in an emergency; a failed start never leaves the dish off (reconcile runs `emergency_end`).
* **Backstop (`--max-emergency-secs`, 6 h).** `Controller::backstop_due`: an emergency older than that while the battery reads at least 60% **and the useful sun is up on a trusted clock** (so the confirmation can happen the same day; no restore at night, none with an untrusted clock) ends with `emergency_end` reason `max-duration` (any reason, including a Starlink-only emergency that no test window can end). `left_emergency` restarts the discharge confirmation and the Starlink countdown, so the cycle is: cut, held (night included) until the first useful-sun tick after 6 h at 60%+, restored, re-cut 30 minutes later if the panels still do not carry the load. **Snow duty cycle** (`tests/snow.rs`, 100 Ah / 52 V assumed since no README capacity: 5.2 kWh; 90 W load = 1.73 A; emergency draw 25 W = 0.48 A, an unmeasured upper bound): loads on about 3 h on day 1, then about 30 min a day (one restore) and 25 W otherwise, about 650 Wh = 12% of the battery per day. From 70%: true 30% after about 3 days, empty after about 5.5. At 41.8 N in December the useful sun lasts only about 3.5 h around noon, so there is one restore/re-entry per day. Below 60% it never fires. The age counts from the last entry into the emergency (a restart or a failed test window starts it over).
* **Release on stop and watchdog.** `seplos_rs.service`: `ExecStopPost=-network_power on` (every stop, crash, kill, watchdog kill and failed start), `Restart=always`, `RestartSec=5`, `StartLimitIntervalSec=0`, `WatchdogSec=600` with `NotifyAccess=main`; `src/notify.rs` writes `WATCHDOG=1` to `$NOTIFY_SOCKET` only after a whole poll-and-decide cycle (a hung `timedatectl`, `systemctl` or hook stops the pings). Pi hardware watchdog: `hooks/hardware-watchdog.conf` -> `/etc/systemd/system.conf.d/` (`RuntimeWatchdogSec=30`). Restart-after-stop adopts an emergency still in force at the first tick (the target is still active) and cuts again.
* **Startup release.** `Controller::at_start` (used by `main`) begins with `emergency_end` ("startup") pending, so `network_power on` is retried every `hook_retry_secs` until it succeeds, after a Pi reset with the relays still energized and the board not yet reachable (the one-shot `ExecStartPre` cannot retry). An emergency target found active at the first tick is adopted instead and the pending end is dropped. The unit also has `Wants=`/`After=network-online.target`.
* **Backstop end vs a failing end hook.** After a `max-duration` end, while that end hook is still being retried, the hourly reconcile does not adopt the still-active target for `charge_dwell` (no re-cut). Known limits: the backstop acts on the last reading up to `blind_secs` old (a stale 60% or more reading can fire it, which is the safe direction), and its age restarts on every daemon restart, adoption and test window; persisting it across restarts was not done (it would need wall-clock state and its own adoption rules), so a restart loop shorter than 6 h defers the backstop.
* **`emergency_start` order.** `hams-emergency-start`, then `network_power off`, then `pager-duty maintenance begin` last under `timeout -k 5 30`; the pager's failure or hang never changes the hook's exit status.
* **Failing hook shown.** While `emergency_start` or `emergency_end` fails (relay board unreachable: `network_power` retries each channel 3 times), the controller returns it again every `hook_retry_secs` (60 s) and the history page shows `/api/fault` text in red. A relay already energized cannot be released by software while the board is unreachable; the board keeps its state (its own supply), so that needs the runbook below.
* "Charging" = pack current above `--charge-threshold` (default 0.5 A; exit, test windows, hook environment; not entry; the `-5.0` stopgap drop-in is removed at deploy). "Sun up" = the *useful* sun: solar elevation above 15 degrees (`sun::USEFUL_SUN_ELEVATION_DEG`; used for the daylight discharge confirmation, the backstop and the Starlink test window gate; incident 2026-12-19: geometric sunrise (-0.833) cut Macdoel at 69% charge before the panels produced; at 41.8 N in December 15 degrees is reached ~2 h after sunrise and lost ~2 h before sunset), from `--latitude`/`--longitude` and the clock.
* **Clock trust** (`src/clock.rs`): NTP-synchronised, or `--rtc-backed` with a trusted time on file, or an NTP sync seen
  by this process within `--max-free-run-days` (default 7). A clock before 2026-11-01 or earlier than the last saved
  trusted time (`--state-file`) is never trusted.

* **Hooks** (`--command-dir`, default `/usr/libexec/seplos_rs`): `emergency_start` (pager maintenance, `hams-emergency-start`, then `network_power off`: the Starlink dish is powered off through the Waveshare relay channels in `/etc/seplos_rs/loads.conf`) and `emergency_end` (`network_power on` first, then `hams-emergency-end`, then end the pager window). `hams-emergency-start` itself only isolates `hams-emergency.target` (it keeps NetworkManager) and applies power saving; it does not cut the dish, so the relay is what makes the Starlink test meaningful. The template `loads.conf` sets `NETWORK_CHANNELS="15 16"` (Macdoel); if it is blank or TBD `network_power` does nothing, the dish stays on in an emergency, and the Starlink reason is off (nothing to test). Run by full path from that directory only, never from PATH. Refused unless an executable regular file not writable by group/other, in a directory likewise.
**Relay polarity and channels (Macdoel, `NETWORK_CUT_STATE`, default `on`).** `NETWORK_CHANNELS="15 16"`: 15 = router, 16 = Victron 48-6 (Starlink, PoE switch, cameras; its enable). Both relays are energized (ON) to cut the network and enable emergency mode, OFF for normal mode. An unpowered relay board is therefore normal mode (router, Starlink, PoE switch and cameras powered), the fail-safe.

| Mode | `network_power` | Waveshare relay (channels 15 and 16) | Network |
|---|---|---|---|
| emergency (`emergency_start`) | `off` | `waveshare-relay on 15`, `on 16` (ON) | cut, Victron enabled |
| normal (`emergency_end`, startup `ExecStartPre network_power on`) | `on` | `waveshare-relay off 15`, `off 16` (OFF) | powered |

`NETWORK_CUT_STATE=off` inverts both rows. `network_power on|off` keeps its meaning (on = network powered) for the daemon; only the relay command inverts.

* **Simulator** (`tests/sim.rs`): virtual clock, scripted battery/sun/clock/internet/BMS, fake hooks (that can fail), a dish with 10 minutes warm-up, restarts at arbitrary times; in an emergency the BMS current reads 0.00 A. `tests/snow.rs`: real sun, battery model with separate true and BMS charge (25 W in emergency, 0.5 A deadband), recorded cloud pattern (no emergency) and a five-day snow event. Named scenarios plus a seeded soak of 5000 random scenarios (about 3 s in release; `SOAK_SEEDS=50000` takes about 25 s and passes, also 200000) with fault injection (crash while in an emergency, relay board unreachable for hours, BMS blind for hours, clock-trust flapping, the target flipped behind the controller, stuck-in-emergency states) assert: never stuck in the emergency target while everything is fine, every start is justified by the specification, windows end, failed hooks are corrected within the reconcile interval, no Starlink-only start sooner than 14 minutes after a restart or an emergency end, full battery never starts a battery emergency, blind BMS drops the battery reason, and the relays are never energized for more than `max_emergency_secs + hook_retry_secs` while the battery is at 60% or more (also the charging form), failed hooks excepted. `cargo test --release --test sim`; `SEED=n cargo test --release --test sim debug_seed -- --ignored --nocapture` prints one scenario.
* **History page** (`src/history.rs`, `src/web.rs`, `src/index.html`): per-day summaries kept ~20 years plus 48 h of
  5-minute samples, in `--history-dir/history.txt`. Read-only web server, default `127.0.0.1:8080` (`--web-listen off`
  disables). No login: bind to VPN/LAN only. Daily, monthly and annual graphs; the annual view averages by calendar
  month to show winter shortfall. Recorded only while the clock is trusted. Days are UTC plus the longitude's
  whole-hour offset, no daylight saving.
* A failed BMS read changes no state and fires nothing; the serial port is reopened next poll.

## Status

39 unit tests pass, clippy clean (`cargo test`, `cargo clippy --all-targets`). The history page was rendered with
generated data. **Nothing has run against a real battery, a real Pi, a real RTC or Starlink.** The two C bugs I noticed
were not ported: the reply read offset in `bms.c`, and the sign handling of the two's-complement current (here a plain
`i16`). Current is assumed positive while charging, as in the C code; check that on the real battery.

## Not done (needs the user or the Pi)

1. **Pi setup.** Not started. Needs: SSH access to the Pi, how to reach the dev box and the Turris router, the Turris's
   public endpoint (static IP or DDNS), a VPN subnet. Plan: the Pi dials out to the Turris with `PersistentKeepalive`
   (it will be behind unknown NAT at Macdoel), tunnel for management only (SSH, updates), never user traffic; generate
   keys and test while the Pi is on the LAN; SSH over WireGuard only; a watchdog for the tunnel. systemd unit for
   `seplos_rs` (start at boot, restart on failure, run as the hook directory's owner or root, absolute hook path).
   `fake-hwclock` should be removed. I could not reach any machine from this session.
2. **Hook programs and Starlink power control.** Ask how loads are switched (relay, smart plug, GPIO).
3. **RTC.** User will fit a battery. Unknown which SSD/fan card is on the Pi and whether it has an RTC. Pi 5: `vcgencmd
   pmic_read_adc BATT_V` should show the RTC battery (unverified); DS3231: oscillator-stop flag, `hwclock -r` errors.
4. **BMS clock cross-check.** Agreed, not built. The BMS keeps time (`TIME_GET` 0x4D, `TIME_SET` 0x4E) and should
   survive a Pi power loss, so Pi-vs-BMS agreement within about two minutes could confirm the Pi clock. The SEPLOS manual
   (`seplos_c/seplos_manuals/SEPLOS_BMS_Communication_Protocol_V2.0.pdf`) lists the commands but its extracted text gives
   no data format, so read the real battery or find the format elsewhere first. Treat `--rtc-backed` as a claim to
   verify (readable RTC, no oscillator failure, battery voltage OK).
5. **Pager duty in Rust.** `hams_open/pager_duty` is a Python Odoo module with Python daemons. I found no Rust version
   in this repo. The user thinks one is installed on the server **prove1**, which I could not reach (no network access
   from the session; `~/.secrets` is said to have access but the chat was not linked to the user's computer). Find it
   on prove1 (`systemctl list-units --all | grep -i pager`, `ls /usr/local/bin /opt | grep -i pager`) or write a small
   Rust alerter for the Pi (watch the monitor, the relay, disk; email/push).
6. Add the new crate to `FILES` / `LICENSING.md` if the repo's conventions require it (not checked).

## Running

```
cargo build --release
./target/release/seplos_rs --device /dev/ttyUSB0 --latitude 41.83 --longitude -121.92 --rtc-backed
```

Defaults: address 0, pack 1, 19200 baud, poll every 10 s. The C defaults for address and pack were 0 and 1.

## Runbook: recovering Macdoel (remotely and from the site)

Relays 15 (router) and 16 (Victron 48-6: Starlink, PoE switch, cameras) on the Waveshare board (Modbus TCP `192.168.11.3:4196`, its own supply) are **ON = emergency (network cut), OFF = normal**. The board keeps relay state if the Pi dies. Everything is in the journal: `journalctl -u seplos_rs -e`; status page `curl -s http://127.0.0.1:8080/api/status` and `/api/fault` (`null` = no failing hook).

**Log lines** (`seplos_rs:` prefix)

* `emergency_start: reason battery|starlink-down|battery+starlink-down` followed by `running .../emergency_start`: cutting the network. Reason `battery` = charge below 40% or (trusted clock, useful daylight, under 90%) net discharge below 1 A for 30 minutes.
* `emergency_end: reason recovered|test|reconcile|max-duration`: restoring it. `test` = Starlink test window; `reconcile` = the hourly check found the system not in the emergency target (or could not tell); `max-duration` = the backstop.
* `BACKSTOP: the emergency lasted over N s with the battery at 60% or more; restoring the network`: the 6 h limit fired. Expect another cut an hour or more later only if the cause persists (sun up with no charge current, or Starlink down); look at why.
* `HOOK FAILED: <hook>; trying again in 60 s`: the hook exited non-zero or timed out; `network_power` logged `waveshare-relay <on|off> <ch> failed 3 times (board absent or unreachable)` to the journal (`journalctl -t seplos_rs-hook`). It repeats until it works; the page shows it in red.
* `not running <hook>: ...`: a hook file or its directory has the wrong permissions or is missing.
* `read failed: ...` / `/dev/ttyUSB0: ...`: the BMS did not answer (adapter unplugged). After an hour of that the battery reason is dropped (network restored). `cannot notify systemd`: harmless outside systemd.
* `NETWORK_CHANNELS is not set`: the Starlink reason is off (the dish cannot be cut).

**Remote recovery (Pi reachable over the VPN)**

1. `systemctl status seplos_rs`, `journalctl -u seplos_rs -n 100`. A hung daemon is killed by the watchdog within 10 minutes and restarted (relays released on every stop).
2. Network must come back now: `sudo /usr/libexec/seplos_rs/network_power on` (relays OFF). Check: `waveshare-relay status 15` / `16` (or read the coils with the board's Modbus tool at `192.168.11.3:4196`).
3. Restart the daemon: `sudo systemctl restart seplos_rs` (stop releases the relays; the first tick adopts an emergency still in force and cuts again only if a reason holds). Leave the emergency target by hand only if needed: `sudo /usr/local/sbin/hams-emergency-end`.
4. To keep the network up while debugging, `sudo systemctl stop seplos_rs` (relays released, nothing re-cuts); start it again afterwards.
5. If `network_power on` keeps failing: the board is unreachable (check the Pi to board LAN, `ping 192.168.11.3`, `nc -vz 192.168.11.3 4196`). The relays then stay as they were; a router/Victron already cut stays cut, which is why the Pi cannot fix it alone: use the site steps.

**Site visit**

1. Router and Victron 48-6 enable are relays 15 and 16: with the board's own supply on, switch both relays OFF at the board (or remove their control wiring/enable) to power the network. An unpowered board is also normal mode.
2. Power-cycle the Pi (hardware watchdog `RuntimeWatchdogSec=30` should have reset a hung one already). On boot `ExecStartPre=network_power on` releases the relays.
3. If the daemon keeps crashing, `sudo systemctl stop seplos_rs` and `sudo systemctl disable seplos_rs` hold the network on (relays released on stop); investigate with `journalctl -u seplos_rs -b`. Re-enable once fixed.

## BMS current deadband (2026-12-19)

The BMS reports 0.00 A for currents below about 0.48 A (smallest nonzero value in 576 history samples; 0.00 with the network loads cut), so its state-of-charge counter probably does not count the emergency draw (Pi, 48-12 V converter, relay box with two relays energized, switch, Victron standby, LEDs; unmeasured) and reads high after a long emergency. To-do (low): install an ammeter at Macdoel; `tools/ammeter_draw.py` turns its log (CSV `time,amps[,volts]`, site in the emergency state) into the mean and peak draw and says whether the BMS could see it; the visit steps are in hams_com `docs/runbooks/MACDOEL_VISIT_RUNBOOK.md`. What it does to the rules:

* Entry (net discharge below -1 A, loads on), exit (needs charging above 0.5 A or full), test windows: a 0.00 A reading is neither charging nor a discharge there, no defect.
* Low-SOC 40% and test abort 30% cannot fire from the emergency draw; there is nothing more to shed then. Backstop (60%+) keeps restoring 30 min a day on a high reading (about 1% of the battery a day, against 12% for the emergency itself).
* Known limit, not fixed: an exit on weak sun after a long emergency trusts the reading (50%+), so a night can follow with less true charge than shown. Holding the site off instead would risk leaving Starlink off; an ammeter is the fix.
* Dish heater: fixed, see below.

## Cold battery and its built-in heater (2026-12-26)

The Macdoel bank is Trophy 48V100E-1. Its specification book (hams_com `local_resources/trophy_battery/`) gives a charging range of 0 to 45 C (discharging -10 to 50 C) and built-in 100 W heaters run by the BMS: near 0 C the charging current, if available, is diverted to them, and charging resumes by itself once the pack is warm. So a cold site can stay dark until there has been enough solar power to heat the battery; that is expected. Bruce's understanding (not verified) is that the heater runs from external solar power. The book does not say whether the diverted current shows in the pack current the BMS reports, so do not count on it: while warming, the current may read zero or negative. The exit rule is unchanged (it still waits for charging or a full pack), and `cold_stall_note` logs the wait.

## Dish snow-melt heater policy (2026-12-19, Bruce approved)

`src/heater.rs` (`Heater`, pure and time-injected like the controller) decides; `main.rs` runs the calls on one worker thread (`heater_worker`) through `hooks/dish_heater` (`set auto|off`, `power`, wrapping `starlink-dish ... --yes-really`; never mode `on`). The poll loop only does `done_rx.try_recv()` and `heater.tick()`, so nothing can block it. Policy on: `DISH_HEATER_POLICY="on"` in loads.conf (default off: no dish call ever), thresholds `DISH_HEATER_ON_SOC` 60, `DISH_HEATER_ON_CHARGING_SOC` 50 (needs trusted clock, useful sun, charging), `DISH_HEATER_OFF_SOC` 45. No snow signal: the dish status has no heating or snow field and there is no weather source, so the rule is battery-only and `AUTO` leaves the heating decision to the dish. Rules: calls only when wish != applied; one change per 10 min (the first call after a start only syncs, applied starts unknown); failures back off 1, 2, 4, 8, 10 min; no call while `controller.in_emergency()` (includes test windows) or a hook is failing, wish drops to `OFF` and 120 s of dish boot time follow; one call in flight at a time. Events (`set-auto`, `set-off`, `...-failed`, `status` with power, `period` with seconds) go to the history file as `H,unix,what,soc,power_w|-,secs|-` (last 1000) and the journal. Measure the real heating draw from the `status` rows during the first `AUTO` period in snow. Tests: heater unit tests; simulator invariant 11 (no call in an emergency, retries at least 60 s apart, changes at least 600 s apart, Auto only at 45% or more) in the whole soak (`SOAK_SEEDS=50000` passes) plus named scenarios; `the_heater_never_flaps_over_fifty_thousand_seeds`. After 24 h of accumulated emergency (stale charge, see "BMS current deadband") the wish stays `OFF` until the battery reads 90%+ while charging. Not done: no real-dish write has been tested from this daemon; the coordinator does the first one. Install the hook and `starlink-dish` (aarch64 musl) next to the other hooks and set the policy on.

