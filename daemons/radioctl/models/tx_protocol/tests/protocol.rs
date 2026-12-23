// SPDX-License-Identifier: AGPL-3.0-or-later
//! The whole-protocol model: invariants I1 to I4 and recovery, and the broken variants that must be caught.
use stateright::{Checker, HasDiscoveries, Model};
use tx_protocol_models::protocol::{recovery, Cfg, Proto};

fn run(cfg: Cfg) -> impl Checker<Proto> {
    Proto::new(cfg).checker().threads(8).spawn_bfs().join()
}

fn report(name: &str, c: &impl Checker<Proto>) {
    eprintln!("{name}: {} unique states", c.unique_state_count());
}

fn violated(cfg: Cfg, property: &'static str) -> bool {
    // Stops at the first violated property: a broken variant only has to be caught.
    let c = Proto::new(cfg)
        .checker()
        .threads(8)
        .finish_when(HasDiscoveries::AnyFailures)
        .spawn_bfs()
        .join();
    report_path(&c, property)
}

/// For a variant that breaks two properties: runs until both are decided, so the named one is found.
fn violated_among_others(cfg: Cfg, property: &'static str) -> bool {
    let c = run(cfg);
    report_path(&c, property)
}

fn report_path(c: &impl Checker<Proto>, property: &'static str) -> bool {
    let found = c.discovery(property).is_some();
    if let Some(path) = c.discovery(property) {
        eprintln!("counterexample for {property}:");
        for a in path.into_actions() {
            eprintln!("  {a:?}");
        }
    }
    found
}

const I1: &str = "I1: an off request is never outrun by a PTT-on";
const I2: &str = "I2: no move while a radio may be keyed or hot";
const I3: &str = "I3: no PTT-on while the switch moves or settles";
const I4: &str = "I4: the carrier never outlives w + c (plus c per failed off write)";

#[test]
// Tests [@ANCHOR: radioctl_models_init_states]
// Tests [@ANCHOR: radioctl_models_actions]
// Tests [@ANCHOR: radioctl_models_next_state]
// Tests [@ANCHOR: radioctl_models_tick_allowed]
// Tests [@ANCHOR: radioctl_models_i1_ok]
fn the_design_holds_i1_to_i4() {
    let c = run(Cfg::design());
    report("design", &c);
    c.assert_properties();
}

#[test]
fn so2r_holds_i1_to_i4() {
    let c = run(Cfg::so2r());
    report("two radios on one switch", &c);
    c.assert_properties();
}

#[test]
fn so2r_never_wedges() {
    let r = recovery(&Proto::new(Cfg::so2r_recovery()));
    eprintln!("so2r recovery: {} states, {} stuck", r.states, r.stuck);
    assert_eq!(r.stuck, 0, "stuck example: {:?}", r.example);
}

#[test]
// Tests [@ANCHOR: radioctl_models_recovery]
fn the_design_never_wedges() {
    let r = recovery(&Proto::new(Cfg::recovery()));
    eprintln!("design recovery: {} states, {} stuck", r.states, r.stuck);
    assert_eq!(r.stuck, 0, "stuck example: {:?}", r.example);
}

#[test]
fn the_design_holds_with_a_failing_off_write() {
    let mut cfg = Cfg::design();
    cfg.off_fails = 1;
    cfg.unkeys = 0;
    cfg.drops = 0;
    let c = run(cfg);
    report("design with one failed off write", &c);
    // A failed off keeps the lease (no Return, no Confirmed until an off is sent), and I4 holds with one call timeout added per
    // failed write.
    for p in [I1, I2, I3, I4] {
        assert!(c.discovery(p).is_none(), "{p}");
    }
}

#[test]
fn rig_side_keying_that_is_reported_blocks_moves() {
    let mut cfg = Cfg::design();
    cfg.ext_reported = 1;
    cfg.unkeys = 0;
    cfg.relay_kills = 0;
    cfg.drops = 0;
    cfg.deaths = 0;
    let c = run(cfg);
    report("design with reported rig-side keying", &c);
    for p in [I1, I2, I3] {
        assert!(c.discovery(p).is_none(), "{p}");
    }
}

#[test]
fn dropping_the_counter_check_breaks_i1() {
    let mut cfg = Cfg::design();
    cfg.no_epoch_check = true;
    assert!(violated(cfg, I1));
}

#[test]
fn a_snapshot_taken_at_dequeue_breaks_i1() {
    let mut cfg = Cfg::design();
    cfg.snap_at_dequeue = true;
    assert!(violated(cfg, I1));
}

#[test]
fn an_off_sender_that_ignores_the_port_breaks_i1() {
    let mut cfg = Cfg::design();
    cfg.off_bypasses_lock = true;
    assert!(violated(cfg, I1));
}

#[test]
fn a_dying_actor_that_leaves_no_off_breaks_i1() {
    let mut cfg = Cfg::design();
    cfg.die_without_guard = true;
    assert!(violated(cfg, I1));
}

#[test]
fn an_off_confirmation_not_tied_to_its_lease_breaks_i2() {
    let mut cfg = Cfg::design();
    cfg.untagged_confirm = true;
    assert!(violated(cfg, I2));
}

#[test]
fn moving_with_a_lease_out_breaks_i2() {
    let mut cfg = Cfg::design();
    cfg.move_with_lease_out = true;
    assert!(violated(cfg, I2));
}

#[test]
fn returning_the_lease_before_the_off_is_confirmed_breaks_i2() {
    let mut cfg = Cfg::design();
    cfg.return_before_off = true;
    assert!(violated(cfg, I2));
}

#[test]
fn skipping_the_hot_switch_delay_breaks_i2() {
    let mut cfg = Cfg::design();
    cfg.no_hot_delay = true;
    assert!(violated(cfg, I2));
}

#[test]
fn freeing_an_expired_lease_without_an_off_breaks_i2() {
    let mut cfg = Cfg::design();
    cfg.expiry_without_off = true;
    assert!(violated(cfg, I2));
}

#[test]
fn granting_a_lease_while_the_switch_moves_breaks_i3() {
    let mut cfg = Cfg::design();
    cfg.grant_while_moving = true;
    assert!(violated(cfg, I3));
}

#[test]
fn arming_the_watchdog_late_and_leaving_no_guard_breaks_i4() {
    let mut cfg = Cfg::design();
    cfg.arm_after_write = true;
    cfg.die_without_guard = true;
    assert!(violated_among_others(cfg, I4));
}

#[test]
fn an_owner_that_never_asks_again_strands_a_lease() {
    let mut cfg = Cfg::recovery();
    cfg.no_owner_retry = true;
    let r = recovery(&Proto::new(cfg));
    eprintln!("no owner retry: {} states, {} stuck", r.states, r.stuck);
    assert!(r.stuck > 0);
}

#[test]
fn an_owner_that_never_expires_a_lease_strands_a_dead_radios_lease() {
    let mut cfg = Cfg::recovery();
    cfg.no_lease_expiry = true;
    let r = recovery(&Proto::new(cfg));
    eprintln!("no lease expiry: {} states, {} stuck", r.states, r.stuck);
    assert!(r.stuck > 0);
}

// The windows that remain. These are expected to be violated: the test records that the model sees them.

#[test]
fn residual_a_write_already_in_the_serial_path_can_outrun_an_off() {
    let mut cfg = Cfg::design();
    cfg.inflight_after_death = true;
    assert!(violated(cfg, I1));
}

#[test]
fn residual_unreported_rig_side_keying_defeats_i2() {
    let mut cfg = Cfg::design();
    cfg.ext_unreported = 1;
    assert!(violated(cfg, I2));
}

#[test]
// Tests [@ANCHOR: radioctl_models_recovery]
// Tests [@ANCHOR: radioctl_models_explore]
fn the_recovery_pass_explores_the_same_states_as_the_checker() {
    // recovery() keeps its own graph (compactly, to stay small in memory); its state count must equal the checker's on the same model.
    let cfg = Cfg::recovery();
    let c = run(cfg.clone());
    let r = recovery(&Proto::new(cfg));
    assert_eq!(r.states, c.unique_state_count());
}
