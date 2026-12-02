// SPDX-License-Identifier: AGPL-3.0-or-later
//! One lock for the whole process that keeps keying through radioctl and an RF-path switch (an
//! antenna selector, a band decoder, an amplifier's operate line) from overlapping: a command that
//! can put RF on the air holds the shared side from before it is queued until the rig has answered
//! (for `SendCw` until the estimated end of the text, see `RigHandle::run`),
//! and a switch holds the exclusive side from its keyed-state check to its last relay write.
//! Keying that does not go through radioctl (a hardware PTT line, a front-panel key) cannot be
//! stopped here; the switch re-reads the keyed state of every rig before each write instead.

use tokio::sync::{RwLock, RwLockReadGuard, RwLockWriteGuard};

static LOCK: RwLock<()> = RwLock::const_new(());

// [@ANCHOR: radioctl_core_tx_switch_keying]
/// Taken by every command that can transmit ([`crate::op::Op::transmits`]) around its execution:
/// waits while a switch is in flight, and a switch waits for it. Unkeying never takes it.
pub async fn keying() -> RwLockReadGuard<'static, ()> {
    LOCK.read().await
}

// [@ANCHOR: radioctl_core_tx_switch_switching]
/// Taken by an RF-path switch for its whole duration: waits for commands that are keying, and
/// holds off new ones until it is dropped.
pub async fn switching() -> RwLockWriteGuard<'static, ()> {
    LOCK.write().await
}
