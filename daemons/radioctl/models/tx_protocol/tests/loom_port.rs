// SPDX-License-Identifier: AGPL-3.0-or-later
//! I1 on the port critical section, exhaustively over thread interleavings (loom).
use std::panic::catch_unwind;
use tx_protocol_models::port::{check, check_bounded, check_later_key_may_key, Variant};

fn finds_violation(v: Variant, offs: usize) -> bool {
    catch_unwind(|| {
        check(v, offs);
    })
    .is_err()
}

#[test]
fn the_design_holds_with_one_off_sender() {
    let runs = check(Variant::Correct, 1);
    eprintln!("one off sender: {runs} interleavings explored (exhaustive)");
}

#[test]
// Tests [@ANCHOR: radioctl_models_check_bounded]
fn the_design_holds_with_two_off_senders_up_to_three_preemptions() {
    let runs = check_bounded(Variant::Correct, 2, Some(3));
    eprintln!("two off senders: {runs} interleavings explored (preemption bound 3)");
}

#[test]
// Tests [@ANCHOR: radioctl_models_check_later_key_may_key]
fn a_key_submitted_after_the_off_request_may_key() {
    check_later_key_may_key();
}

#[test]
fn dropping_the_counter_bump_is_caught() {
    assert!(finds_violation(Variant::NoBump, 1));
}

#[test]
fn checking_outside_the_lock_is_caught() {
    assert!(finds_violation(Variant::CheckBeforeLock, 1));
}

#[test]
fn an_off_sender_that_bypasses_a_busy_lock_is_caught() {
    assert!(finds_violation(Variant::OffBypassesLock, 1));
}

#[test]
fn taking_the_snapshot_at_dequeue_is_caught() {
    assert!(finds_violation(Variant::SnapshotAtDequeue, 1));
}
