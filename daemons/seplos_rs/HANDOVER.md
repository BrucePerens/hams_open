# seplos_rs handover (2026-12-07)

## What this is

A Rust rewrite of `BrucePerens/seplos_c`, for the Raspberry Pi that goes to Macdoel, California next week. That Pi is a
bulk relay for a receiver serving up to 200 users, powered from a solar system. `seplos_rs` talks to the SEPLOS BMS
(protocol 2.0, ASCII over RS-485), decides whether the battery is in an **emergency**, and runs hook programs when that
changes. The old C status printer and its text/HTML/JSON output were dropped on purpose. The C repo is untouched.

License: AGPL-3.0-or-later (SPDX header on every source file). Code is in `daemons/seplos_rs/`; `README.md` there is the
user documentation.

## Rules as built

* **Enter emergency** when the clock is untrusted, OR the sun is up and the battery is neither charging nor full (>= 90%), OR charge <= 20%.
* **Leave emergency** only when the clock is trusted AND the sun is up AND the battery is charging or full (>= 90%) AND charge >= 30%.
  Between 20% and 30% the state sticks.
* "Charging" = pack current above `--charge-threshold` (default 0.5 A). "Sun up" = solar elevation above -0.833 degrees,
  from `--latitude`/`--longitude` and the clock. Macdoel is about 41.83 N, -121.92 E (west).
* **Clock trust** (`src/clock.rs`): NTP-synchronised, or `--rtc-backed` with a trusted time on file, or an NTP sync seen
  by this process within `--max-free-run-days` (default 7). A clock before 2026-11-01 or earlier than the last saved
  trusted time (`--state-file`) is never trusted.

**Restarts:** the emergency state is kept in `--emergency-file` (default `/var/lib/seplos_rs/emergency`; present = in an emergency). It is written before `emergency_start` and removed after `emergency_end`. A monitor that starts with the file present resumes the emergency and runs `emergency_end` once the exit rule holds, so restarting or stopping the service never leaves the system stuck in the emergency target. Delete the file to forget an emergency.

**Starlink down:** the monitor checks the internet every `--net-check-interval` (60 s) by fetching each `--net-url` (default `https://hams.com/`; repeat the option to add a second target) with `curl`, 10 s timeout; any one answering counts. No success for `--starlink-down-secs` (15 min) enters an emergency with the reason `starlink-down` (snow on the dish or a broken dish). hams.com being down alone would cause a false emergency: add a second `--net-url` to avoid it (open question: which cheap second target). Emergency reasons are kept as a set and the emergency ends only when none holds: a charging battery cannot end a Starlink emergency, and Starlink coming back cannot end a low-battery one. While `starlink-down` holds, the existing probe windows (`probe_start`, which powers the network) recheck the internet every `--starlink-recheck-secs` (3 h) but only while the battery charges in daylight (or the clock is untrusted); the check runs inside the window, and a success clears the reason. Ending an emergency restarts the 15-minute countdown.

**Reconcile:** every `--reconcile-interval` (1 h, and at the first reading after a start) the monitor asks `systemctl is-active --emergency-target` (`hams-emergency.target`). If the system is in the emergency but the monitor thinks all is normal, `emergency_end` runs when the exit rule holds, otherwise the emergency is adopted. The pager maintenance flag is not read separately: `emergency_end` clears it.
* **Hooks** (`--command-dir`, default `/usr/libexec/seplos_rs`): `emergency_start` (turn off every load except the Pi and
  the solar system: cameras, receivers, transceivers, network), `emergency_end` (turn everything back on), `probe_start`
  and `probe_end` (power only the network). Run by full path from that directory only, never from PATH. Refused unless
  an executable regular file not writable by group/other, in a directory likewise. **The hook programs themselves do not
  exist yet**; I do not know how each load is switched.
* **Probe windows** (`src/probe.rs`): in an emergency, every `--probe-interval` (6 h) run `probe_start`, and
  `--probe-duration` (15 min) later `probe_end`, so the Pi can reach NTP (the emergency cuts Starlink) and a snow-covered
  dish can melt and connect. Leaving the emergency cancels a window without running `probe_end`.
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
