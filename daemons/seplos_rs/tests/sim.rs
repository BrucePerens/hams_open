// SPDX-License-Identifier: AGPL-3.0-or-later
//! Time-compressed simulator for the emergency controller.
//!
//! A virtual clock, a scripted battery, sun, clock trust, internet and BMS link, the emergency
//! hooks as fakes (that can fail), a dish that needs time to warm up, and controller restarts at
//! arbitrary times. The fear: the controller keeps Starlink wrongly powered off (stuck in an
//! emergency, nobody within a 5-hour drive) or flaps. Named scenarios cover each transition; the
//! soak runs thousands of seeded random scenarios and checks the invariants listed on [`Sim::check`].

use seplos_rs::emergency::{Config, Controller, Hook, Mode, Reading, World};
use seplos_rs::heater::{Action, DishMode, Heater, HeaterConfig};

const STEP: u64 = 10;
const WARMUP: u64 = 600;
const H: u64 = 3600;

/// One stretch of constant conditions.
#[derive(Clone, Copy, Debug)]
struct Seg {
    dur: u64,
    soc: f32,
    sun: bool,
    charging: bool,
    trusted: bool,
    internet: bool,
    serial: bool,
}

impl Seg {
    fn day(dur: u64) -> Self {
        Self {
            dur,
            soc: 70.0,
            sun: true,
            charging: true,
            trusted: true,
            internet: true,
            serial: true,
        }
    }
    fn soc(self, soc: f32) -> Self {
        Self { soc, ..self }
    }
    fn night(self) -> Self {
        Self {
            sun: false,
            charging: false,
            ..self
        }
    }
    fn net(self, internet: bool) -> Self {
        Self { internet, ..self }
    }
    fn clock(self, trusted: bool) -> Self {
        Self { trusted, ..self }
    }
    fn serial(self, serial: bool) -> Self {
        Self { serial, ..self }
    }
    fn discharging(self) -> Self {
        Self {
            charging: false,
            ..self
        }
    }
}

#[derive(Clone, Debug)]
struct Scenario {
    segs: Vec<Seg>,
    /// Controller restarts (virtual seconds).
    restarts: Vec<u64>,
    /// Pi resets: like a restart, but the emergency target is gone too.
    reboots: Vec<u64>,
    /// The relay board is unreachable until then: hooks fail and the unit's one-shot
    /// `ExecStopPost`/`ExecStartPre` cannot release the relays.
    board_down_until: u64,
    /// `emergency_end` with reason `max-duration` frees the relays but fails and leaves the
    /// emergency target active until then.
    end_stuck_until: u64,
    /// Percent of hook runs that fail until `fail_until`.
    fail_pct: u64,
    fail_until: u64,
    /// Percent of `systemctl is-active` calls that cannot be run (until `fail_until`).
    sysctl_fail_pct: u64,
    /// The network relay is configured (the Starlink reason exists).
    starlink: bool,
    /// Times at which somebody flips the emergency target behind the controller's back.
    sys_toggles: Vec<u64>,
    /// Percent of dish snow-melt set calls that fail (on top of an unpowered dish) until `dish_fail_until`.
    dish_fail_pct: u64,
    dish_fail_until: u64,
}

impl Default for Scenario {
    fn default() -> Self {
        Self {
            segs: Vec::new(),
            restarts: Vec::new(),
            reboots: Vec::new(),
            board_down_until: 0,
            end_stuck_until: 0,
            fail_pct: 0,
            fail_until: 0,
            sysctl_fail_pct: 0,
            starlink: true,
            sys_toggles: Vec::new(),
            dish_fail_pct: 0,
            dish_fail_until: 0,
        }
    }
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn chance(&mut self, pct: u64) -> bool {
        self.below(100) < pct
    }
}

#[derive(Default, Debug)]
struct Stats {
    starts: u64,
    ends: u64,
    windows: u64,
    backstops: u64,
    battery_entries: u64,
    starlink_entries: u64,
    degraded_entries: u64,
    retries: u64,
    log: Vec<(u64, Hook)>,
    final_sys: bool,
    /// The relays were energized (network cut) at the end.
    final_cut: bool,
    /// The longest stretch the relays stayed energized.
    longest_cut: u64,
    /// Every dish heater call: time, action, whether it worked.
    dish_calls: Vec<(u64, Action, bool)>,
    /// The successful snow-melt mode changes of the dish: time and new mode.
    dish_changes: Vec<(u64, DishMode)>,
    /// The mode the simulated dish ended in.
    final_dish_mode: Option<DishMode>,
}

/// The fake world: hooks flip `sys` (unless they fail); the dish works `WARMUP` after power on.
struct Env {
    t: u64,
    sys: bool,
    dish_on_since: Option<u64>,
    internet: bool,
    sysctl_down: bool,
}

impl World for Env {
    fn net_ok(&mut self) -> bool {
        self.internet && self.dish_on_since.is_some_and(|s| self.t - s >= WARMUP)
    }
    fn system_in_emergency(&mut self) -> Option<bool> {
        (!self.sysctl_down).then_some(self.sys)
    }
}

// The specification, written independently of the controller.
/// Some battery cause holds: low charge, or the panels did not carry the load for the whole
/// confirmation time (`confirmed`, tracked by the simulator from the polls).
fn spec_enter(r: &Seg, confirmed: bool) -> bool {
    r.soc < 40.0 || (r.trusted && r.sun && !r.charging && r.soc < 90.0 && confirmed)
}

fn spec_clear(r: &Seg) -> bool {
    r.soc >= 50.0 && (!r.trusted || r.soc >= 90.0 || r.charging)
}

/// The relay board is unreachable from the first reboot until `board_down_until`.
fn board_down_at(sc: &Scenario, t: u64) -> bool {
    sc.reboots.iter().min().is_some_and(|r| t >= *r) && t < sc.board_down_until
}

fn seg_at(sc: &Scenario, t: u64) -> Option<Seg> {
    let mut at = 0;
    for s in &sc.segs {
        if t < at + s.dur {
            return Some(*s);
        }
        at += s.dur;
    }
    None
}

fn total(sc: &Scenario) -> u64 {
    sc.segs.iter().map(|s| s.dur).sum()
}

/// Run a scenario, panicking (with `name`) on any violated invariant.
///
/// Invariants, checked every tick:
/// 1. Never stuck: while the internet is up and the battery is fine (trusted: daylight, charging
///    or full, 50 %+; degraded clock: 50 %+; or no BMS) for 8 hours, the system is not in an emergency.
/// 2. Entering is justified: a start from normal mode needs a battery cause by the specification,
///    or the internet really down for 13 minutes (or the system already in the target).
/// 3. Test windows always end, within one window plus a step.
/// 4. A failed hook never leaves the system out of step with the controller beyond the next
///    hourly reconcile (either direction), and never leaves the dish off with the target inactive
///    beyond it either.
/// 5. A Starlink-only start never comes sooner than 14 minutes after a restart or an emergency end,
///    and never when the network relay is not configured.
/// 6. Full battery (90 %+, trusted clock) never starts a battery emergency from normal mode.
/// 7. With no BMS answer for over an hour the battery reason is dropped.
/// 8. Daylight-not-charging alone never starts an emergency within `daylight_confirm_secs` of one
///    ending, and only after that many seconds of continuous discharge (no flap).
/// 9. A test window opens only in a Starlink-only emergency.
/// 10. In useful daylight on a trusted clock, the relays are never energized for more than `max_emergency_secs + hook_retry_secs` (a few
///     steps of slack) while the battery is at 60 % or more and charging, and, the stronger form,
///     while it is at 60 % or more at all (any stuck state): failed hooks excepted, since a dead
///     relay board cannot be released by software.
fn simulate(name: &str, sc: &Scenario, seed: u64) -> Stats {
    let cfg = Config {
        starlink_enabled: sc.starlink,
        ..Config::default()
    };
    let mut st = Stats::default();
    let mut env = Env {
        t: 0,
        sys: false,
        dish_on_since: Some(0),
        internet: true,
        sysctl_down: false,
    };
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut restarts: Vec<(u64, bool)> = sc.restarts.iter().map(|r| (*r, false)).collect();
    restarts.extend(sc.reboots.iter().map(|r| (*r, true)));
    restarts.sort_unstable();
    let mut ri = 0;
    let mut base = 0;
    let mut c = Controller::new(cfg, 0);
    // The dish heater policy (on) and its simulated dish: its mode lives in the dish, so it
    // survives a daemon restart; a set call needs the dish powered and booted and may fail.
    let hcfg = HeaterConfig {
        enabled: true,
        ..HeaterConfig::default()
    };
    let mut heater = Heater::new(hcfg, 0);
    let mut dish_mode = DishMode::Off;
    let mut drng = Rng(seed.wrapping_mul(0xA24B_AED4_963E_E407) | 1);
    let mut last_attempt: Option<u64> = None;
    let mut last_change: Option<u64> = None;
    let mut good_since: Option<u64> = None;
    let mut testing_since: Option<u64> = None;
    let mut mismatch_since: Option<u64> = None;
    let mut dish_bad_since: Option<u64> = None;
    let mut down_since: Option<u64> = None;
    let mut last_down_seen = 0;
    let mut last_run_start = 0;
    let mut quiet_since = 0; // restart or emergency end
    let mut last_leave: Option<u64> = None;
    let mut blind_since: Option<u64> = None;
    let mut last_fail = 0;
    // A hook that reported success without effect: the controller cannot know until the reconcile.
    let mut last_lie = 0;
    let mut last_seg: Option<Seg> = None;
    let mut disc_run: Option<u64> = None;
    let mut cut_since: Option<u64> = None;
    let mut healthy_cut_since: Option<u64> = None;
    let mut charging_cut_since: Option<u64> = None;
    let mut toggles = sc.sys_toggles.clone();
    toggles.sort_unstable();
    let mut ti = 0;
    let end = total(sc);
    let mut t = 0;
    while t < end {
        env.t = t;
        let Some(s) = seg_at(sc, t) else { break };
        env.internet = s.internet;
        env.sysctl_down = t < sc.fail_until && rng.chance(sc.sysctl_fail_pct);
        if env.sysctl_down {
            last_fail = t;
        }
        if ri < restarts.len() && t >= restarts[ri].0 {
            let reboot = restarts[ri].1;
            ri += 1;
            base = t;
            // The daemon starts with `emergency_end` pending; a reboot also loses the target.
            c = Controller::at_start(cfg, 0);
            heater = Heater::new(hcfg, 0);
            last_attempt = None;
            last_change = None;
            disc_run = None;
            if reboot {
                env.sys = false;
                last_fail = t;
            }
            quiet_since = t;
            last_leave = None;
            // The service unit's ExecStopPost and ExecStartPre switch the dish on if it was off.
            if env.dish_on_since.is_none() && !board_down_at(sc, t) {
                env.dish_on_since = Some(t);
            }
            testing_since = None;
            // The relays were released for the restart, so the backstop clocks start over.
            cut_since = None;
            healthy_cut_since = None;
            charging_cut_since = None;
        }
        if ti < toggles.len() && t >= toggles[ti] {
            // Someone runs systemctl behind the controller's back; the hourly reconcile must cope.
            ti += 1;
            // (Not when a hook that claimed success silently left the relays energized while the
            // controller is normal: flipping the target then hides the
            // only sign of it. A hook that lies about success is outside the fault model;
            // `network_power` exits non-zero when a channel fails.)
            if !(env.dish_on_since.is_none() && c.mode() == Mode::Normal) {
                env.sys = !env.sys;
            }
            last_fail = t;
            good_since = None;
        }
        if !s.internet {
            if down_since.is_none() {
                last_run_start = t;
            }
            down_since.get_or_insert(t);
            last_down_seen = t;
        } else {
            down_since = None;
        }
        let reading = s.serial.then_some(Reading {
            soc: s.soc,
            charging: s.charging,
            // In an emergency the draw (25 W at most) is below the BMS's deadband: 0.00 A.
            amps: if s.charging {
                5.0
            } else if env.sys {
                0.0
            } else {
                -2.0
            },
            clock_trusted: s.trusted,
            sun_up: s.sun,
        });
        // The specification's discharge run: every poll in normal mode a discharge in useful sun.
        if reading.is_some()
            && c.mode() == Mode::Normal
            && s.trusted
            && s.sun
            && !s.charging
            && s.soc < 90.0
        {
            disc_run.get_or_insert(t);
        } else {
            disc_run = None;
        }
        let confirmed = disc_run.is_some_and(|r| t - r + STEP >= cfg.daylight_confirm_secs);
        if s.serial {
            last_seg = Some(s);
            blind_since = None;
        } else {
            blind_since.get_or_insert(t);
        }
        let before = c.mode();
        let sys_before = env.sys;
        let dish_cold = env.dish_on_since.is_none_or(|d| t - d < WARMUP);
        let hooks = c.tick(t - base, reading, &mut env);
        for h in hooks {
            st.log.push((t, h.clone()));
            if std::env::var("SIMTRACE").is_ok() {
                eprintln!(
                    "{t} {h:?} before={before:?} sys={} dish={:?} base={base}",
                    env.sys, env.dish_on_since
                );
            }
            // How this run of the hook goes. Kinds of failure: nothing happened (reported or
            // silent), or the relay half-worked (dish state changed, reported).
            let board_down = board_down_at(sc, t);
            let sticky =
                matches!(&h, Hook::End(w) if w == "max-duration") && t < sc.end_stuck_until;
            let fails = board_down || sticky || (t < sc.fail_until && rng.chance(sc.fail_pct));
            let mut kind = if board_down || sticky {
                0
            } else if fails {
                rng.below(4)
            } else {
                9
            };
            // A hook that claims success without effect can only be caught through the target, so
            // that failure is silent only when the target actually changes.
            if kind == 1 && matches!(h, Hook::End(_)) && !sys_before {
                kind = 0;
            }
            if kind == 1 && matches!(h, Hook::Start(_)) && sys_before {
                kind = 0;
            }
            if fails {
                last_fail = t;
            }
            if fails && kind == 1 {
                last_lie = t;
            }
            let reported_ok = !fails || kind == 1;
            match &h {
                Hook::Start(why) => {
                    st.starts += 1;
                    if !fails {
                        env.sys = true;
                        env.dish_on_since = None;
                    } else if kind >= 2 {
                        // The relay went off but the target did not come up.
                        env.dish_on_since = None;
                    }
                    if before == Mode::Normal {
                        let down_long =
                            t - last_down_seen <= 70 && last_down_seen - last_run_start >= 13 * 60;
                        let battery = last_seg.is_some_and(|l| spec_enter(&l, confirmed));
                        assert!(
                            battery || down_long || sys_before || dish_cold,
                            "{name}: unjustified start {why:?} at {t} (seg {s:?})"
                        );
                        if why.contains("battery") {
                            st.battery_entries += 1;
                            assert!(
                                !(s.serial && s.trusted && s.soc >= 90.0),
                                "{name}: full battery caused a battery emergency at {t}"
                            );
                            if !s.trusted && !sys_before {
                                st.degraded_entries += 1;
                                assert!(s.soc < 40.0 || !s.serial, "{name}: degraded start at {t}");
                            }
                            // 8. no flap from the daylight criterion alone
                            if !sys_before && last_seg.is_some_and(|l| l.soc >= 40.0) {
                                if let Some(l) = last_leave {
                                    assert!(
                                        t - l >= cfg.daylight_confirm_secs - STEP,
                                        "{name}: daylight-only re-entry {} s after leaving at {t}",
                                        t - l
                                    );
                                }
                            }
                        }
                        if why == "starlink-down" {
                            st.starlink_entries += 1;
                            assert!(
                                sc.starlink,
                                "{name}: starlink start without a configured relay at {t}"
                            );
                            assert!(
                                t - quiet_since >= 14 * 60,
                                "{name}: starlink-only start {} s after quiet at {t}",
                                t - quiet_since
                            );
                        }
                    } else if matches!(before, Mode::Testing { .. }) {
                        let battery = last_seg.is_some_and(|l| l.soc <= 30.0);
                        assert!(
                            battery
                                || t - last_down_seen <= 130
                                || dish_cold
                                || (why == "battery" && last_seg.is_some_and(|l| !spec_clear(&l))),
                            "{name}: window failed with the internet up at {t}"
                        );
                    }
                }
                Hook::End(why) => {
                    st.ends += 1;
                    if why == "max-duration" {
                        st.backstops += 1;
                    }
                    if why == "test" {
                        st.windows += 1;
                        assert!(
                            (before != Mode::Emergency || !c.battery_reason()) && sc.starlink,
                            "{name}: test window with the battery reason at {t}"
                        );
                    }
                    if !fails {
                        env.sys = false;
                        env.dish_on_since = Some(env.dish_on_since.unwrap_or(t));
                        if sys_before {
                            env.dish_on_since = Some(t);
                        }
                    } else if sticky {
                        // The relays are released but ending the target failed.
                        env.dish_on_since = Some(env.dish_on_since.unwrap_or(t));
                    } else if kind >= 2 {
                        // The target ended but the relay would not switch on.
                        env.sys = false;
                    }
                    if why == "recovered" || why == "max-duration" {
                        quiet_since = t;
                    }
                }
            }
            if !reported_ok || fails {
                st.retries += u64::from(fails);
            }
            c.hook_result(&h, !fails || kind == 1, t - base);
        }
        if before != Mode::Normal && c.mode() == Mode::Normal {
            last_leave = Some(t);
        }
        // The dish heater (the same rule as the daemon: left alone in an emergency or while a hook fails).
        let hbusy = c.in_emergency() || c.failing_hook().is_some();
        let mono = t - base;
        match heater.tick(mono, reading, hbusy) {
            Some(Action::Set(m)) => {
                // 11. the dish is never called during an emergency or a test window, retries are
                // at least a minute apart, and a successful change is at least 10 minutes after the last.
                assert!(
                    !c.in_emergency(),
                    "{name}: dish set call in an emergency at {t}"
                );
                if let Some(p) = last_attempt {
                    assert!(t - p >= 60, "{name}: dish retry after {} s at {t}", t - p);
                }
                if m == DishMode::Auto {
                    assert!(
                        last_seg.is_some_and(|l| l.soc >= hcfg.off_soc),
                        "{name}: heater Auto at {t} with the battery below {} ({last_seg:?})",
                        hcfg.off_soc
                    );
                }
                let powered = env.dish_on_since.is_some_and(|d| t - d >= 60);
                let ok = powered && !(t < sc.dish_fail_until && drng.chance(sc.dish_fail_pct));
                st.dish_calls.push((t, Action::Set(m), ok));
                // (Only a failed call is followed by a backoff.)
                last_attempt = (!ok).then_some(t);
                let first = heater.applied().is_none();
                if ok {
                    if !first {
                        if let Some(lc) = last_change {
                            assert!(
                                t - lc >= hcfg.min_change_secs,
                                "{name}: dish mode changed {} s after the last change at {t}",
                                t - lc
                            );
                        }
                        last_change = Some(t);
                    }
                    if dish_mode != m {
                        st.dish_changes.push((t, m));
                    }
                    dish_mode = m;
                }
                heater.set_done(m, ok, mono);
            }
            Some(Action::Status) => {
                assert!(
                    !c.in_emergency(),
                    "{name}: dish status call in an emergency at {t}"
                );
                st.dish_calls.push((t, Action::Status, true));
                heater.status_done(mono);
            }
            None => {}
        }
        // 3. windows end
        if let Mode::Testing { started } = c.mode() {
            let first = *testing_since.get_or_insert(t);
            assert!(
                t - (started + base) <= cfg.test_window + 2 * STEP,
                "{name}: test window open too long at {t}"
            );
            // Only a failed hook (which restarts the window at the next retry) stretches it.
            assert!(
                t - first <= cfg.test_window + 2 * STEP || last_fail >= first,
                "{name}: test window open too long without a failed hook at {t}"
            );
        } else {
            testing_since = None;
        }
        // 4. out of step with the system, and a stranded dish
        let out_of_step = match c.mode() {
            Mode::Normal => env.sys,
            Mode::Emergency => !env.sys,
            Mode::Testing { .. } => false,
        };
        if out_of_step {
            let since = (*mismatch_since.get_or_insert(t)).max(last_fail);
            assert!(
                t - since <= cfg.reconcile_interval + 2 * STEP,
                "{name}: out of step with the system since {since}, now {t} ({:?}, sys {})",
                c.mode(),
                env.sys
            );
        } else {
            mismatch_since = None;
        }
        if !env.sys && env.dish_on_since.is_none() && !matches!(c.mode(), Mode::Testing { .. }) {
            let since = (*dish_bad_since.get_or_insert(t)).max(last_fail);
            assert!(
                t - since <= cfg.reconcile_interval + 2 * STEP,
                "{name}: dish left off with the target inactive since {since}, now {t} ({:?})",
                c.mode()
            );
        } else if env.dish_on_since.is_some() {
            dish_bad_since = None;
        }
        // 10. no relay stays energized past the backstop while the battery is healthy
        if env.dish_on_since.is_none() {
            let since = *cut_since.get_or_insert(t);
            st.longest_cut = st.longest_cut.max(t - since);
        } else {
            cut_since = None;
        }
        let limit = cfg.max_emergency_secs + cfg.hook_retry_secs + 2 * STEP;
        for (on, since, what) in [
            (
                s.serial && s.soc >= 60.0 && s.sun && s.trusted,
                &mut healthy_cut_since,
                "at 60 % or more",
            ),
            (
                s.serial && s.soc >= 60.0 && s.sun && s.trusted && s.charging,
                &mut charging_cut_since,
                "charging at 60 % or more",
            ),
        ] {
            if on && env.dish_on_since.is_none() {
                let from = (*since.get_or_insert(t))
                    .max(last_fail)
                    .max(last_lie + cfg.reconcile_interval);
                assert!(
                    t.saturating_sub(from) <= limit,
                    "{name}: relays energized since {from}, now {t}, {what} ({:?})",
                    c.mode()
                );
            } else {
                *since = None;
            }
        }
        // 7. blind
        if let Some(b) = blind_since {
            if t - b > cfg.blind_secs + 2 * STEP {
                assert!(
                    !c.battery_reason(),
                    "{name}: blind but battery reason at {t}"
                );
            }
        }
        // 1. never stuck
        let good = s.internet
            && (!s.serial
                || (s.trusted && (s.sun && s.soc >= 90.0 || s.charging && s.soc >= 50.0))
                || (!s.trusted && s.soc >= 50.0));
        if good {
            let since = *good_since.get_or_insert(t.max(sc.fail_until));
            if t >= since + 8 * H {
                assert!(
                    !env.sys,
                    "{name}: stuck in the emergency target at {t}, good since {since} ({:?})",
                    c.mode()
                );
                assert!(
                    env.dish_on_since.is_some(),
                    "{name}: dish still off at {t}, good since {since}"
                );
            }
        } else {
            good_since = None;
        }
        t += STEP;
    }
    st.final_sys = env.sys;
    st.final_cut = env.dish_on_since.is_none();
    st.final_dish_mode = Some(dish_mode);
    st
}

fn run_named(name: &str, segs: Vec<Seg>) -> Stats {
    simulate(
        name,
        &Scenario {
            segs,
            ..Scenario::default()
        },
        1,
    )
}

fn count(st: &Stats, f: impl Fn(&Hook) -> bool) -> usize {
    st.log.iter().filter(|(_, h)| f(h)).count()
}

#[test]
fn snow_day_enters_tests_every_three_hours_and_leaves_when_it_melts() {
    let st = run_named(
        "snow",
        vec![
            Seg::day(H),
            Seg::day(6 * H).net(false),
            Seg::day(6 * H),
            Seg::day(2 * H),
        ],
    );
    // Entered once (~15 min after the snow), failed windows re-enter, one window works.
    assert!(count(&st, |h| matches!(h, Hook::Start(r) if r == "starlink-down")) >= 2);
    assert_eq!(st.windows, 2, "one window fails, the next works");
    assert!(!st.final_sys);
}

#[test]
fn night_without_charging_never_tests_and_the_wait_is_not_lost() {
    let st = run_named(
        "night",
        vec![
            Seg::day(H),
            Seg::day(H).net(false),
            Seg::day(10 * H).night().soc(60.0).net(false),
            Seg::day(H).net(false),
        ],
    );
    // No window and no backstop at night; the first daylight (after 12 h) ends it either way.
    let first_end = st
        .log
        .iter()
        .find(|(_, h)| matches!(h, Hook::End(_)))
        .map(|(t, _)| *t)
        .expect("an end");
    assert!(first_end >= 12 * H, "no end at night: {first_end}");
}

#[test]
fn low_battery_at_night_recovers_in_daylight() {
    let st = run_named(
        "lowbat",
        vec![
            Seg::day(H).night().soc(60.0),
            Seg::day(3 * H).night().soc(18.0),
            Seg::day(3 * H).soc(25.0),
            Seg::day(3 * H).soc(55.0),
        ],
    );
    assert_eq!(count(&st, |h| matches!(h, Hook::Start(_))), 1);
    assert_eq!(
        count(&st, |h| matches!(h, Hook::End(r) if r == "recovered")),
        1
    );
}

#[test]
fn full_battery_at_93_percent_never_enters() {
    let st = run_named(
        "full",
        vec![
            Seg::day(6 * H).soc(93.0),
            Seg::day(6 * H).soc(93.0).discharging(),
            Seg::day(6 * H).soc(93.0).night(),
        ],
    );
    assert_eq!(st.starts, 0);
}

#[test]
fn degraded_clock_uses_charge_only_and_exits_clock_free() {
    let st = run_named(
        "degraded",
        vec![
            Seg::day(3 * H).clock(false).soc(80.0).night(),
            Seg::day(2 * H).clock(false).soc(25.0).night(),
            Seg::day(2 * H).clock(false).soc(35.0).night(),
            Seg::day(3 * H).clock(false).soc(60.0),
        ],
    );
    assert_eq!(
        count(&st, |h| matches!(h, Hook::Start(r) if r == "battery")),
        1
    );
    assert_eq!(
        count(&st, |h| matches!(h, Hook::End(r) if r == "recovered")),
        1
    );
}

#[test]
fn degraded_clock_with_starlink_down_still_tests_and_recovers() {
    run_named(
        "degraded_starlink",
        vec![
            Seg::day(H).clock(false),
            Seg::day(8 * H).clock(false).net(false).night(),
            Seg::day(9 * H).clock(false).night(),
        ],
    );
}

#[test]
fn unreadable_bms_prefers_starlink_on() {
    run_named(
        "blind",
        vec![
            Seg::day(H).night().soc(15.0),
            Seg::day(10 * H).serial(false),
            Seg::day(H).serial(false),
        ],
    );
}

#[test]
fn crash_in_an_emergency_adopts_it_and_the_relays_end_released() {
    // The controller is rebuilt cold (the unit's ExecStopPost released the relays) while the
    // target is still active: the first tick adopts it and cuts again, and a later end releases.
    for r in (H..4 * H).step_by(1370) {
        let sc = Scenario {
            segs: vec![Seg::day(4 * H).night().soc(15.0), Seg::day(12 * H)],
            restarts: vec![r],
            ..Scenario::default()
        };
        let st = simulate("crash adopt", &sc, r);
        assert_eq!(
            count(&st, |h| matches!(h, Hook::Start(_))),
            2,
            "restart at {r}"
        );
        assert_eq!(
            count(&st, |h| matches!(h, Hook::End(_))),
            1,
            "restart at {r}"
        );
        assert!(!st.final_sys && !st.final_cut);
    }
}

#[test]
fn crash_after_the_battery_recovered_ends_the_adopted_emergency_at_once() {
    let sc = Scenario {
        segs: vec![
            Seg::day(H).night().soc(15.0),
            Seg::day(30 * 60).soc(70.0),
            Seg::day(6 * H).soc(70.0),
        ],
        restarts: vec![H + 400],
        ..Scenario::default()
    };
    let st = simulate("crash adopt end", &sc, 5);
    assert_eq!(count(&st, |h| matches!(h, Hook::Start(_))), 1);
    assert!(count(&st, |h| matches!(h, Hook::End(_))) >= 1);
    assert!(!st.final_sys && !st.final_cut);
}

#[test]
fn relay_board_unreachable_for_hours_is_retried_and_released_when_it_returns() {
    let sc = Scenario {
        segs: vec![
            Seg::day(3 * H).night().soc(15.0),
            Seg::day(6 * H).soc(70.0),
            Seg::day(6 * H),
        ],
        fail_pct: 100,
        fail_until: 8 * H,
        ..Scenario::default()
    };
    let st = simulate("board down", &sc, 4);
    // One run a minute for hours, never a pause longer than the retry interval.
    assert!(st.retries >= 200, "retries {}", st.retries);
    assert!(!st.final_sys && !st.final_cut);
}

#[test]
fn bms_read_failures_for_hours_in_an_emergency_end_it_after_the_blind_period() {
    let sc = Scenario {
        segs: vec![
            Seg::day(H).night().soc(15.0),
            Seg::day(5 * H).serial(false),
            Seg::day(2 * H).night().soc(15.0),
            Seg::day(10 * H),
        ],
        ..Scenario::default()
    };
    let st = simulate("bms blind", &sc, 6);
    let first_end = st
        .log
        .iter()
        .find(|(_, h)| matches!(h, Hook::End(_)))
        .map(|(t, _)| *t)
        .expect("an end while blind");
    // Last reading at the end of hour one; one blind hour later the battery reason is dropped.
    assert!(
        (2 * H - STEP..2 * H + 60).contains(&first_end),
        "ended at {first_end}"
    );
    assert_eq!(count(&st, |h| matches!(h, Hook::Start(_))), 2);
    assert!(!st.final_sys && !st.final_cut);
}

#[test]
fn clock_trust_flapping_during_emergencies_never_strands_the_network() {
    for seed in 1..40_u64 {
        let mut r = Rng(seed.wrapping_mul(0x2545_F491_4F6C_DD1D) | 1);
        let mut segs = Vec::new();
        for i in 0..80 {
            let seg = Seg::day(300 + r.below(1800))
                .soc([20.0, 45.0, 60.0, 93.0][r.below(4) as usize])
                .clock(r.chance(50));
            segs.push(if i % 3 == 0 { seg.night() } else { seg });
        }
        segs.push(Seg::day(9 * H));
        let st = simulate(
            "clock jumps",
            &Scenario {
                segs,
                ..Scenario::default()
            },
            seed,
        );
        assert!(!st.final_sys && !st.final_cut, "seed {seed}");
    }
}

#[test]
fn the_target_flipped_behind_the_controllers_back_is_reconciled() {
    for seed in 1..40_u64 {
        let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let sc = Scenario {
            segs: vec![
                Seg::day(2 * H),
                Seg::day(4 * H).night().soc(15.0),
                Seg::day(14 * H),
            ],
            sys_toggles: (0..3).map(|_| r.below(8 * H)).collect(),
            ..Scenario::default()
        };
        let st = simulate("target flipped", &sc, seed);
        assert!(!st.final_sys && !st.final_cut, "seed {seed}");
    }
}

#[test]
fn a_stuck_battery_emergency_is_cycled_by_the_backstop() {
    // 60 % in daylight with no charge current ever (a covered panel, a dead current sensor): the
    // exit rule can never hold. Six hours cut, an hour restored, and again only while it persists.
    let st = run_named(
        "stuck battery",
        vec![
            Seg::day(H),
            Seg::day(21 * H).soc(60.0).discharging(),
            Seg::day(9 * H),
        ],
    );
    let ends = count(&st, |h| matches!(h, Hook::End(r) if r == "max-duration"));
    assert!(ends >= 3, "backstop ends {ends}");
    assert!(
        st.longest_cut <= 6 * H + 60 + 2 * STEP,
        "cut for {}",
        st.longest_cut
    );
    assert!(!st.final_sys && !st.final_cut);
}

#[test]
fn a_stuck_starlink_emergency_at_night_is_cycled_by_the_backstop() {
    let st = run_named(
        "stuck starlink",
        vec![
            Seg::day(H),
            Seg::day(20 * H).night().soc(60.0).net(false),
            Seg::day(9 * H),
        ],
    );
    // The backstop waits for useful daylight: no restore during the 20 night hours.
    let ends: Vec<u64> = st
        .log
        .iter()
        .filter(|(_, h)| matches!(h, Hook::End(r) if r == "max-duration"))
        .map(|(t, _)| *t)
        .collect();
    assert!(
        !ends.is_empty() && ends.iter().all(|t| *t >= 21 * H),
        "{ends:?}"
    );
    assert!(!st.final_sys && !st.final_cut);
}

#[test]
fn a_flat_battery_is_never_released_by_the_backstop() {
    let st = run_named(
        "flat",
        vec![
            Seg::day(H),
            Seg::day(20 * H).night().soc(25.0),
            Seg::day(9 * H),
        ],
    );
    // Only the calm era at the end (70 %) may use it, never the flat stretch before.
    assert!(st
        .log
        .iter()
        .all(|(t, h)| !matches!(h, Hook::End(r) if r == "max-duration") || *t >= 21 * H));
    assert!(st.longest_cut >= 20 * H - STEP);
}

#[test]
fn reboot_with_the_relays_energized_and_the_board_down_releases_them_when_it_returns() {
    // Night, 45 %: no emergency rule applies after the reset, so only the startup end can free
    // the relays. The board is unreachable for a while; the one-shot ExecStartPre failed.
    for (down, seed) in [(300, 1), (1200, 2), (2 * H, 3), (5 * H + 7, 4)] {
        let reboot = 3 * H;
        let sc = Scenario {
            segs: vec![
                Seg::day(2 * H).night().soc(15.0),
                Seg::day(H).night().soc(45.0),
                Seg::day(8 * H).night().soc(45.0),
            ],
            reboots: vec![reboot],
            board_down_until: reboot + down,
            ..Scenario::default()
        };
        let st = simulate("reboot board down", &sc, seed);
        assert!(!st.final_sys && !st.final_cut, "down for {down}");
        let freed = st
            .log
            .iter()
            .find(|(t, h)| *t >= reboot + down && matches!(h, Hook::End(_)))
            .map(|(t, _)| *t)
            .expect("an end after the board came back");
        // The retries run every hook_retry_secs, so within one retry (and a step) of its return.
        assert!(
            freed <= reboot + down + Config::default().hook_retry_secs + STEP,
            "freed at {freed}, board back at {}",
            reboot + down
        );
    }
}

#[test]
fn reboot_at_night_with_45_percent_does_not_stay_dark() {
    let sc = Scenario {
        segs: vec![
            Seg::day(H).night().soc(15.0),
            Seg::day(10 * H).night().soc(45.0),
        ],
        reboots: vec![H + 100],
        board_down_until: H + 100 + 10 * 60,
        ..Scenario::default()
    };
    let st = simulate("reboot night", &sc, 9);
    assert!(!st.final_sys && !st.final_cut);
}

#[test]
fn a_backstop_end_that_fails_to_leave_the_target_is_not_undone_by_the_reconcile() {
    let sc = Scenario {
        segs: vec![Seg::day(H + 1800), Seg::day(30 * H).soc(60.0).discharging()],
        end_stuck_until: 29_400,
        ..Scenario::default()
    };
    let st = simulate("stuck end", &sc, 3);
    let first = st
        .log
        .iter()
        .find(|(_, h)| matches!(h, Hook::End(r) if r == "max-duration"))
        .map(|(t, _)| *t)
        .expect("backstop");
    // No start (re-cut) before the discharge has been confirmed again.
    assert!(
        !st.log.iter().any(|(t, h)| matches!(h, Hook::Start(_))
            && *t > first
            && *t < first + Config::default().daylight_confirm_secs),
        "{:?}",
        st.log
    );
}

#[test]
fn restarts_at_every_stage_recover() {
    for r in (0..30 * H).step_by(970) {
        let sc = Scenario {
            segs: vec![
                Seg::day(H),
                Seg::day(10 * H).net(false),
                Seg::day(4 * H).soc(15.0).night().net(false),
                Seg::day(15 * H),
            ],
            restarts: vec![r, r + 400],
            ..Scenario::default()
        };
        simulate("restart", &sc, r);
    }
}

#[test]
fn failing_hooks_are_retried_within_the_hour() {
    for seed in 1..60 {
        let sc = Scenario {
            segs: vec![
                Seg::day(4 * H),
                Seg::day(6 * H).net(false),
                Seg::day(4 * H).soc(10.0).night(),
                Seg::day(18 * H),
            ],
            fail_pct: 70,
            fail_until: 20 * H,
            ..Scenario::default()
        };
        simulate("failhooks", &sc, seed);
    }
}

#[test]
fn restart_storm_while_starlink_is_down_keeps_it_on() {
    // Restarting every 7 minutes never lets 15 minutes pass: the safe direction.
    let sc = Scenario {
        segs: vec![Seg::day(H), Seg::day(3 * H).net(false)],
        restarts: (1..30).map(|i| H + i * 420).collect(),
        ..Scenario::default()
    };
    let st = simulate("storm", &sc, 3);
    assert_eq!(st.starts, 0);
}

#[test]
fn weak_sun_morning_does_not_flap() {
    // 25 % at night, then a weak sun: 60 %, 0.6 A with the loads off (charging), then loads back
    // on (net discharge) for hours. One emergency, one exit, and no re-entry inside the hour.
    let st = run_named(
        "weaksun",
        vec![
            Seg::day(H).night().soc(25.0),
            Seg::day(2 * H).soc(60.0),
            Seg::day(6 * H).soc(60.0).discharging(),
        ],
    );
    let times: Vec<u64> = st
        .log
        .iter()
        .filter(|(_, h)| matches!(h, Hook::Start(_)))
        .map(|(t, _)| *t)
        .collect();
    assert!(times.len() >= 2, "{times:?}");
    let exit = st
        .log
        .iter()
        .find(|(_, h)| matches!(h, Hook::End(_)))
        .map(|(t, _)| *t)
        .expect("exit");
    assert!(
        times[1] >= exit + Config::default().daylight_confirm_secs - STEP,
        "re-entered {} s after the exit",
        times[1] - exit
    );
}

/// Dawn of 2026-12-19 at Macdoel (41.83 N, 121.92 W; sunrise 15:30 UTC = 07:30 local): battery 69 %
/// and discharging until `charge_start` (seconds after 00:00 UTC), the sun flag taken from the real
/// sun position with the useful-sun threshold.
fn dawn(name: &str, charge_start: u64) -> Stats {
    use seplos_rs::sun::{is_up, is_useful};
    let day = 1_797_638_400.0_f64;
    let (lat, lon) = (41.83, -121.92);
    assert!(is_up(day + 15.6 * H as f64, lat, lon));
    let mut segs = vec![Seg::day(15 * H).night().soc(69.0).discharging()];
    let mut t = 15 * H;
    while t < 24 * H {
        let sun = is_useful(day + t as f64, lat, lon);
        let s = Seg {
            sun,
            ..Seg::day(60).soc(69.0)
        };
        segs.push(if t < charge_start { s.discharging() } else { s });
        t += 60;
    }
    run_named(name, segs)
}

#[test]
fn dawn_2026_12_19_at_macdoel_is_not_an_emergency() {
    // Charging starts at 09:20 local (17:20 UTC), before the sun reaches 15 degrees (17:25 UTC):
    // sunrise itself (the incident) and the two hours after raise no emergency.
    let st = dawn("dawn", 17 * H + 20 * 60);
    assert_eq!(st.starts, 0, "{:?}", st.log);
}

#[test]
fn dawn_with_charging_at_0930_local_is_not_an_emergency() {
    // 15 degrees is passed at 17:25:12 UTC; charging from 17:30 leaves five minutes of useful sun
    // without charge, far short of the confirmation time: no emergency (it used to be one).
    let st = dawn("dawn0930", 17 * H + 30 * 60);
    assert_eq!(st.starts, 0, "{:?}", st.log);
}

#[test]
fn daylight_without_any_charging_enters_half_an_hour_after_the_sun_passes_15_degrees() {
    let st = dawn("nocharge", 24 * H);
    let first = st
        .log
        .iter()
        .find(|(_, h)| matches!(h, Hook::Start(_)))
        .map(|(t, _)| *t);
    let t = first.expect("an emergency");
    assert!(
        (17 * H + 55 * 60..17 * H + 58 * 60).contains(&t),
        "entered at {t}"
    );
}

#[test]
fn unconfigured_network_relay_means_no_starlink_emergency() {
    let sc = Scenario {
        segs: vec![Seg::day(H), Seg::day(12 * H).net(false)],
        starlink: false,
        ..Scenario::default()
    };
    let st = simulate("norelay", &sc, 1);
    assert_eq!(st.starts, 0);
}

#[test]
fn no_test_window_while_the_battery_reason_holds() {
    let st = run_named(
        "nowindow",
        vec![
            Seg::day(H),
            Seg::day(H).net(false),
            Seg::day(8 * H).net(false).soc(25.0),
            Seg::day(6 * H).net(false).soc(60.0),
        ],
    );
    let first = st
        .log
        .iter()
        .find(|(_, h)| matches!(h, Hook::End(r) if r == "test"))
        .map(|(t, _)| *t)
        .expect("a window after the battery recovers");
    assert!(first >= 10 * H, "window at {first}");
}

#[test]
fn a_start_that_half_works_never_strands_the_dish() {
    for seed in 1..80 {
        let sc = Scenario {
            segs: vec![
                Seg::day(2 * H).night().soc(20.0),
                Seg::day(14 * H).soc(70.0),
            ],
            fail_pct: 100,
            fail_until: 6 * H,
            ..Scenario::default()
        };
        simulate("halfstart", &sc, seed);
    }
}

#[test]
fn relay_failing_transiently_or_for_good_is_retried_and_recovers() {
    for (pct, until) in [(50, 8 * H), (100, 8 * H), (100, 20 * H)] {
        for seed in 1..30 {
            let sc = Scenario {
                segs: vec![Seg::day(H), Seg::day(5 * H).net(false), Seg::day(30 * H)],
                fail_pct: pct,
                fail_until: until,
                ..Scenario::default()
            };
            simulate("relay", &sc, seed);
        }
    }
}

#[test]
fn systemctl_that_cannot_run_prefers_normal_mode() {
    for seed in 1..30 {
        let sc = Scenario {
            segs: vec![Seg::day(2 * H).night().soc(15.0), Seg::day(20 * H)],
            fail_pct: 100,
            sysctl_fail_pct: 100,
            fail_until: 6 * H,
            ..Scenario::default()
        };
        simulate("sysctl", &sc, seed);
    }
}

fn random_scenario(seed: u64) -> Scenario {
    let mut r = Rng(seed.wrapping_mul(0xD1B5_4A32_D192_ED03) | 1);
    let mut dr = Rng(seed.wrapping_mul(0x2545_F491_4F6C_DD1D) | 1);
    let mut segs = Vec::new();
    let chaos = 12 * H + r.below(24 * H);
    let mut at = 0;
    while at < chaos {
        let dur = 600 + r.below(6 * H);
        let sun = r.chance(50);
        // One segment in eight is a stuck sensor or a covered panel: 60 %, sun, no charge current.
        if r.chance(12) {
            segs.push(Seg::day(dur).soc(60.0).discharging());
            at += dur;
            continue;
        }
        segs.push(Seg {
            dur,
            soc: [
                5.0, 15.0, 20.0, 25.0, 30.0, 35.0, 45.0, 55.0, 60.0, 89.0, 93.0, 100.0,
            ][r.below(12) as usize],
            sun,
            charging: sun && r.chance(70),
            trusted: r.chance(80),
            internet: r.chance(60),
            serial: r.chance(90),
        });
        at += dur;
    }
    // A calm era: everything fine, in one of the shapes that must end any emergency.
    let calm = match r.below(4) {
        0 => Seg::day(9 * H),
        1 => Seg::day(9 * H).soc(93.0).discharging(),
        2 => Seg::day(9 * H).clock(false).soc(60.0).night(),
        _ => Seg::day(9 * H).serial(false),
    };
    segs.push(calm);
    let n = r.below(4);
    let restarts = (0..n).map(|_| r.below(at + 9 * H)).collect();
    let fail = r.chance(35);
    let reboots: Vec<u64> = if r.chance(15) {
        vec![r.below(at)]
    } else {
        Vec::new()
    };
    let board_down_until = reboots.first().map_or(0, |b| b + r.below(3 * H));
    let end_stuck_until = if r.chance(10) { r.below(at) } else { 0 };
    Scenario {
        segs,
        restarts,
        reboots,
        board_down_until,
        end_stuck_until,
        fail_pct: if fail { 10 + r.below(90) } else { 0 },
        fail_until: if fail { at } else { 0 },
        sysctl_fail_pct: if fail { r.below(30) } else { 0 },
        starlink: r.chance(80),
        sys_toggles: if r.chance(20) {
            (0..1 + r.below(3)).map(|_| r.below(at)).collect()
        } else {
            Vec::new()
        },
        // (Its own generator, so the other draws of every seed stay as they were.)
        dish_fail_pct: if dr.chance(40) { 10 + dr.below(90) } else { 0 },
        dish_fail_until: at,
    }
}

fn soak_seeds() -> u64 {
    std::env::var("SOAK_SEEDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(5000)
}

#[test]
fn soak_random_scenarios_hold_every_invariant() {
    let mut all = Stats::default();
    for seed in 1..=soak_seeds() {
        let sc = random_scenario(seed);
        let st = simulate(&format!("seed {seed}"), &sc, seed);
        // The calm era must end any emergency.
        assert!(!st.final_sys, "seed {seed}: ended in an emergency");
        assert!(
            !st.final_cut,
            "seed {seed}: ended with the relays energized"
        );
        all.starts += st.starts;
        all.ends += st.ends;
        all.windows += st.windows;
        all.backstops += st.backstops;
        all.battery_entries += st.battery_entries;
        all.starlink_entries += st.starlink_entries;
        all.degraded_entries += st.degraded_entries;
        all.retries += st.retries;
        all.dish_changes.extend(st.dish_changes.iter().copied());
        all.dish_calls.extend(st.dish_calls.iter().copied());
    }
    eprintln!("soak coverage: {all:?}");
    assert!(all.backstops >= 50, "backstops {}", all.backstops);
    assert!(all.windows >= 200, "windows {}", all.windows);
    assert!(
        all.battery_entries >= 500,
        "battery {}",
        all.battery_entries
    );
    assert!(
        all.starlink_entries >= 500,
        "starlink {}",
        all.starlink_entries
    );
    assert!(
        all.degraded_entries >= 100,
        "degraded {}",
        all.degraded_entries
    );
    // The heater was exercised both ways, and some calls failed.
    assert!(all.dish_changes.iter().any(|c| c.1 == DishMode::Auto));
    assert!(all.dish_changes.iter().any(|c| c.1 == DishMode::Off));
    assert!(all.dish_calls.iter().any(|c| !c.2));
}

#[test]
#[ignore]
fn debug_seed() {
    let seed: u64 = std::env::var("SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(8);
    let sc = random_scenario(seed);
    eprintln!("{sc:#?}");
    let st = simulate("debug", &sc, seed);
    for (t, h) in &st.log {
        eprintln!("{t} {h:?}");
    }
}

// ---- the dish snow-melt heater (`seplos_rs::heater`), driven by the same simulator ----

/// A night (no sun, no charge) battery that goes slowly through `soc_at(step)` with noise of at
/// most `noise` percent, one 10 minute segment per step.
fn noisy_path(steps: u64, noise: f32, soc_at: impl Fn(u64) -> f32, seed: u64) -> Vec<Seg> {
    let mut r = Rng(seed | 1);
    (0..steps)
        .map(|i| {
            let n = (r.below(2001) as f32 / 1000.0 - 1.0) * noise;
            Seg::day(600).night().soc(soc_at(i) + n)
        })
        .collect()
}

// Tests [@ANCHOR: seplos_rs_heater_decide]
// Tests [@ANCHOR: seplos_rs_heater_tick]
#[test]
fn the_heater_follows_a_slow_noisy_battery_through_both_thresholds_without_flapping() {
    for seed in 1..=200 {
        // 42 % up to 72 % over 16 h, then down to 42 % over 20 h (above the 40 % emergency line); noise of +-1.5 % on every reading.
        let segs = noisy_path(
            216,
            1.5,
            |i| {
                if i < 96 {
                    42.0 + 30.0 * i as f32 / 96.0
                } else {
                    72.0 - 30.0 * (i - 96) as f32 / 120.0
                }
            },
            seed,
        );
        let st = run_named_seed("slow", segs, seed);
        let modes: Vec<DishMode> = st.dish_changes.iter().map(|c| c.1).collect();
        assert_eq!(
            modes,
            [DishMode::Auto, DishMode::Off],
            "seed {seed}: {:?}",
            st.dish_changes
        );
        assert_eq!(st.final_dish_mode, Some(DishMode::Off));
    }
}

fn run_named_seed(name: &str, segs: Vec<Seg>, seed: u64) -> Stats {
    simulate(
        name,
        &Scenario {
            segs,
            ..Scenario::default()
        },
        seed,
    )
}

// Tests [@ANCHOR: seplos_rs_heater_decide]
#[test]
fn sunny_charging_turns_the_heater_on_at_50_and_it_stays_to_45() {
    let st = run_named(
        "sunny",
        vec![
            Seg::day(H).soc(52.0),
            Seg::day(H).night().soc(47.0),
            Seg::day(H).night().soc(44.0),
        ],
    );
    let modes: Vec<DishMode> = st.dish_changes.iter().map(|c| c.1).collect();
    assert_eq!(
        modes,
        [DishMode::Auto, DishMode::Off],
        "{:?}",
        st.dish_changes
    );
    // 52 % without charging in the sun, or 52 % at night, never turns it on.
    let st = run_named(
        "not charging",
        vec![
            Seg::day(H).night().soc(52.0),
            Seg::day(H).soc(52.0).discharging(),
        ],
    );
    assert!(st.dish_changes.is_empty(), "{:?}", st.dish_changes);
}

// Tests [@ANCHOR: seplos_rs_heater_tick]
#[test]
fn the_dish_is_never_called_during_an_emergency_and_keeps_its_mode_through_one() {
    let st = run_named(
        "emergency",
        vec![
            Seg::day(H).soc(80.0),
            Seg::day(3 * H).soc(25.0).night(),
            Seg::day(4 * H).soc(75.0),
        ],
    );
    let starts: Vec<u64> = st
        .log
        .iter()
        .filter(|(_, h)| matches!(h, Hook::Start(_)))
        .map(|(t, _)| *t)
        .collect();
    let ends: Vec<u64> = st
        .log
        .iter()
        .filter(|(_, h)| matches!(h, Hook::End(_)))
        .map(|(t, _)| *t)
        .collect();
    assert!(!starts.is_empty() && !ends.is_empty(), "{:?}", st.log);
    let (from, to) = (starts[0], *ends.last().expect("end"));
    assert!(
        st.dish_calls.iter().all(|(t, _, _)| *t < from || *t > to),
        "calls {:?} between {from} and {to}",
        st.dish_calls
    );
    // Auto before, and 75 % after wants Auto again, which the dish already has: one change only.
    let modes: Vec<DishMode> = st.dish_changes.iter().map(|c| c.1).collect();
    assert_eq!(modes, [DishMode::Auto], "{:?}", st.dish_changes);
    assert_eq!(st.final_dish_mode, Some(DishMode::Auto));
}

// Tests [@ANCHOR: seplos_rs_heater_set_done]
#[test]
fn failed_dish_calls_are_retried_with_backoff_and_succeed_when_the_dish_answers() {
    let st = simulate(
        "dish failing",
        &Scenario {
            segs: vec![Seg::day(5 * H).soc(70.0)],
            dish_fail_pct: 100,
            dish_fail_until: 3 * H,
            ..Scenario::default()
        },
        1,
    );
    let sets: Vec<(u64, bool)> = st
        .dish_calls
        .iter()
        .filter(|c| matches!(c.1, Action::Set(_)))
        .map(|c| (c.0, c.2))
        .collect();
    let gaps: Vec<u64> = sets.windows(2).map(|w| w[1].0 - w[0].0).collect();
    // 60, 120, 240, 480 s, then every 10 minutes (a step of slack for the 10 s poll).
    for (g, want) in gaps.iter().zip([60, 120, 240, 480, 600, 600]) {
        assert!(*g >= want && *g <= want + STEP, "gaps {gaps:?}");
    }
    let first_ok = sets.iter().find(|c| c.1).expect("a call worked").0;
    assert!(
        (3 * H..3 * H + 600 + STEP).contains(&first_ok),
        "first ok {first_ok}"
    );
    assert_eq!(st.final_dish_mode, Some(DishMode::Auto));
    assert!(sets.iter().filter(|c| !c.1).count() >= 15, "{sets:?}");
}

// Tests [@ANCHOR: seplos_rs_heater_set_done]
// Tests [@ANCHOR: seplos_rs_heater_tick]
#[test]
fn the_heater_never_flaps_over_fifty_thousand_seeds() {
    let cfg = HeaterConfig {
        enabled: true,
        ..HeaterConfig::default()
    };
    for seed in 1..=50_000u64 {
        let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        // Half the seeds wander inside the hysteresis band at night (never any reason to heat);
        // the rest roam everywhere with random sun and charging.
        let band = seed % 2 == 0;
        let fail_pct = r.below(60);
        let mut h = Heater::new(cfg, 0);
        let mut soc: f32 = if band {
            52.0
        } else {
            20.0 + r.below(80) as f32
        };
        let (mut sun, mut charging) = (false, false);
        let mut last_change: Option<u64> = None;
        let mut changes = 0;
        for i in 0..1440u64 {
            let t = i * 60;
            soc += (r.below(1001) as f32 / 1000.0 - 0.5) * if band { 1.5 } else { 4.0 };
            soc = if band {
                soc.clamp(46.0, 59.0)
            } else {
                soc.clamp(0.0, 100.0)
            };
            if !band && r.chance(5) {
                (sun, charging) = (r.chance(50), r.chance(50));
            }
            let reading = Reading {
                soc,
                charging: charging && sun,
                amps: 0.0,
                clock_trusted: true,
                sun_up: sun,
            };
            // Some stretches are emergencies (the dish is cut).
            let emergency = !band && (i / 120) % 5 == 4;
            match h.tick(t, Some(reading), emergency) {
                Some(Action::Set(m)) => {
                    assert!(!emergency, "seed {seed}: call in an emergency");
                    let ok = !r.chance(fail_pct);
                    let first = h.applied().is_none();
                    if ok && !first {
                        if let Some(lc) = last_change {
                            assert!(
                                t - lc >= cfg.min_change_secs,
                                "seed {seed}: change after {} s",
                                t - lc
                            );
                        }
                        last_change = Some(t);
                        changes += 1;
                    }
                    h.set_done(m, ok, t);
                }
                Some(Action::Status) => h.status_done(t),
                None => {}
            }
        }
        assert!(changes <= 1440 * 60 / 600, "seed {seed}: {changes} changes");
        if band {
            assert_eq!(
                h.applied().unwrap_or(DishMode::Off),
                DishMode::Off,
                "seed {seed}"
            );
            assert_eq!(changes, 0, "seed {seed}");
        }
    }
}
