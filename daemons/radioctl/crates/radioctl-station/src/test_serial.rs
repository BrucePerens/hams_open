// SPDX-License-Identifier: AGPL-3.0-or-later
//! One test at a time may use the process-wide RF-path switch lock
//! ([`radioctl_core::tx_switch`]). Tests run on threads of their own, each with its own (often
//! paused-clock) runtime: a test waiting for the lock another test holds across a sleep sees an
//! idle runtime, its clock jumps ahead and its deadlines fire. A test that switches, pulses or
//! powers on holds [`hold`] for its whole body.

use std::sync::{Condvar, Mutex};

static TAKEN: Mutex<bool> = Mutex::new(false);
static FREED: Condvar = Condvar::new();

/// Held by one test at a time; dropping it lets the next one in.
pub struct Serial;

/// Waits (blocking the test's own thread) until no other test holds the switch lock.
pub fn hold() -> Serial {
    let mut taken = TAKEN.lock().unwrap_or_else(|e| e.into_inner());
    while *taken {
        taken = FREED.wait(taken).unwrap_or_else(|e| e.into_inner());
    }
    *taken = true;
    Serial
}

impl Drop for Serial {
    fn drop(&mut self) {
        *TAKEN.lock().unwrap_or_else(|e| e.into_inner()) = false;
        FREED.notify_one();
    }
}
