// SPDX-License-Identifier: AGPL-3.0-or-later
//! The relay keying-layer model: each finding of the 2026-12-08 review is a counterexample against the code on main
//! (`Cfg::current()`), and the token design (`Cfg::fixed()`) holds.
use stateright::{Checker, HasDiscoveries, Model};
use tx_protocol_models::keying::{Cfg, Keying, K1, K2, L1, R1, S1, S2, S3};

const ALL: [&str; 7] = [K1, K2, L1, S1, S2, S3, R1];

fn run(cfg: Cfg) -> impl Checker<Keying> {
    Keying::new(cfg).checker().threads(4).spawn_bfs().join()
}

/// Runs the whole space and prints the counterexample for `property` if there is one.
fn found(cfg: Cfg, property: &'static str) -> bool {
    // One thread, so the printed counterexample is reproducible run to run. A path may go on a step or two past the violating
    // step (the property bits are sticky).
    let c = Keying::new(cfg)
        .checker()
        .threads(1)
        .finish_when(HasDiscoveries::AnyFailures)
        .spawn_bfs()
        .join();
    match c.discovery(property) {
        Some(path) => {
            eprintln!("counterexample for {property}:");
            for a in path.into_actions() {
                eprintln!("  {a:?}");
            }
            true
        }
        None => false,
    }
}

fn holds(cfg: Cfg, props: &[&'static str]) {
    let c = run(cfg);
    eprintln!("{} unique states", c.unique_state_count());
    for p in props {
        assert!(c.discovery(p).is_none(), "{p}");
    }
}

#[test]
// Tests [@ANCHOR: radioctl_models_keying_init_states]
// Tests [@ANCHOR: radioctl_models_keying_actions]
// Tests [@ANCHOR: radioctl_models_keying_next_state]
// Tests [@ANCHOR: radioctl_models_keying_sink_unkey]
// Tests [@ANCHOR: radioctl_models_keying_handle_unkey]
// Tests [@ANCHOR: radioctl_models_keying_end_active]
// Tests [@ANCHOR: radioctl_models_keying_give_back]
fn the_token_design_holds() {
    let c = run(Cfg::fixed());
    eprintln!("fixed: {} unique states", c.unique_state_count());
    c.assert_properties();
}

#[test]
fn the_token_design_holds_without_the_start_mutex_and_with_the_guards_swapped() {
    let mut cfg = Cfg::fixed();
    cfg.serial_start = false;
    cfg.done_before_unclaim = true;
    holds(cfg, &ALL);
}

// ---- finding 8: TxHolds::confirm re-reads the rig generation

#[test]
fn finding_8a_confirm_records_another_sources_key_on() {
    assert!(found(Cfg::current().cat_only(), K1));
}

#[test]
fn finding_8b_confirm_holds_the_table_lock_over_a_hung_rig_call() {
    assert!(found(Cfg::current().cat_only(), K2));
}

#[test]
fn finding_8_fixed_by_the_key_on_token() {
    let mut cfg = Cfg::current().cat_only();
    cfg.confirm_token = true;
    holds(cfg, &[K1, K2]);
}

// ---- finding 9: a stale SdrKeyHandle::unkey cuts a newer transmission

#[test]
fn finding_9_a_stale_unkey_cuts_a_newer_sdr_transmission() {
    let mut cfg = Cfg::current().sdr_only();
    // Everything else fixed, so the counterexample is this finding alone.
    cfg.serial_start = true;
    cfg.unclaim_by_claim = true;
    assert!(found(cfg, S1));
}

#[test]
fn finding_9_fixed_by_the_grant_scoped_unkey() {
    let mut cfg = Cfg::current().sdr_only();
    cfg.serial_start = true;
    cfg.unclaim_by_claim = true;
    cfg.grant_scoped_unkey = true;
    holds(cfg, &[S1, S2, S3]);
}

// ---- finding 10: same-owner double start, and Unclaim by owner

#[test]
fn finding_10a_a_refused_same_owner_start_unkeys_the_winner() {
    let mut cfg = Cfg::current().sdr_only();
    cfg.revokes = 0;
    cfg.hold_releases = 0;
    assert!(found(cfg, S1));
}

#[test]
fn finding_10a_fixed_by_the_start_mutex() {
    let mut cfg = Cfg::current().sdr_only();
    cfg.revokes = 0;
    cfg.hold_releases = 0;
    cfg.serial_start = true;
    holds(cfg, &[S1, S2, S3]);
}

#[test]
fn finding_10b_unclaim_by_owner_depends_on_the_guard_field_order() {
    let mut cfg = Cfg::current().sdr_only();
    cfg.revokes = 0;
    cfg.hold_releases = 0;
    cfg.serial_start = true;
    cfg.done_before_unclaim = true;
    assert!(found(cfg, S1));
}

#[test]
fn finding_10b_fixed_by_unclaim_by_claim() {
    let mut cfg = Cfg::current().sdr_only();
    cfg.revokes = 0;
    cfg.hold_releases = 0;
    cfg.done_before_unclaim = true;
    cfg.unclaim_by_claim = true;
    // Also without the start mutex: the claim identity alone keeps the winner.
    holds(cfg, &[S1, S2, S3]);
}

// ---- finding 12: a failed PTT-off gives the antenna lease back

#[test]
fn finding_12_a_failed_off_frees_the_switch_under_a_carrier() {
    assert!(found(Cfg::current().lease_only(), L1));
}

#[test]
fn finding_12_fixed_by_keeping_the_lease_until_an_off_succeeds() {
    let mut cfg = Cfg::current().lease_only();
    cfg.keep_lease_on_failed_off = true;
    holds(cfg, &[L1]);
}

// ---- finding 18: rotator Stop checked only at goto entry

#[test]
fn finding_18_a_move_is_written_after_a_stop() {
    assert!(found(Cfg::current().rotator_only(), R1));
}

#[test]
fn finding_18_fixed_by_checking_the_stop_counter_at_the_write() {
    let mut cfg = Cfg::current().rotator_only();
    cfg.stop_checked_at_write = true;
    holds(cfg, &[R1]);
}
