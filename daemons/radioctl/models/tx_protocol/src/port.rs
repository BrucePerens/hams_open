// SPDX-License-Identifier: AGPL-3.0-or-later
//! The PTT-on critical section, modelled for `loom`.
//!
//! Real code: one radio actor sends PTT-on; any number of off-only senders (watchdog, kill switch, dying-process sweep, deadman)
//! send PTT-off. The model keeps only what the invariant needs:
//!
//! - `epoch`: the off-request counter. Every key request reads it when it is submitted (its snapshot).
//! - `port`: the lock held for the one PTT-on write (the counter check and the write are both inside it).
//! - `wire`: the serial line. A command is one atomic store; the last value stored is what the rig is left doing.
//! - `asked`: a ghost count of off requests made, so a variant that forgets to bump `epoch` is still judged on what was asked.
//!
//! **I1.** After every thread has finished: if an off request was made (`asked > 0`; the key request was submitted before the
//! threads started), the last command on the wire is an off. Equivalently: no PTT-on follows an off request without a later
//! PTT-off.
//!
//! Loom treats `SeqCst` as acquire/release, so a lock-free (flag) form of the handshake cannot be checked here and is not
//! claimed. The lock form uses only `Mutex` and a `SeqCst` counter that every access reads inside or before the lock.
use loom::sync::atomic::{AtomicUsize, Ordering};
use loom::sync::{Arc, Mutex};
use loom::thread;

const NONE: usize = 0;
const ON: usize = 1;
const OFF: usize = 2;

// [@ANCHOR: radioctl_models_struct_port_variant]
/// The correct protocol and the broken variants the checks must catch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    /// The design: off-senders bump, then take the lock; the actor checks the counter inside the lock.
    Correct,
    /// Off-senders do not bump the counter.
    NoBump,
    /// The actor checks the counter, then takes the lock (check outside the critical section).
    CheckBeforeLock,
    /// The off-sender tries the lock and, if it is busy, sends the off anyway (today's `unkey_inner` after its 1.5 s wait).
    OffBypassesLock,
    /// The actor reads its snapshot when it starts running, not when the key was submitted.
    SnapshotAtDequeue,
}

/// Runs one exhaustive loom model: one actor and `off_senders` off-only senders. Panics (inside loom) when I1 fails.
pub fn check(variant: Variant, off_senders: usize) -> usize {
    check_bounded(variant, off_senders, None)
}

// [@ANCHOR: radioctl_models_check_bounded]
/// Like [`check`], but loom explores only schedules with at most `preemption_bound` forced thread switches (loom's own advice for
/// models with three or more threads: a bound of 3 finds practically every ordering bug). `None` is exhaustive.
pub fn check_bounded(
    variant: Variant,
    off_senders: usize,
    preemption_bound: Option<usize>,
) -> usize {
    let runs = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = runs.clone();
    let mut builder = loom::model::Builder::new();
    builder.preemption_bound = preemption_bound;
    builder.check(move || {
        counted.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let epoch = Arc::new(AtomicUsize::new(0));
        let asked = Arc::new(AtomicUsize::new(0));
        let port = Arc::new(Mutex::new(()));
        let wire = Arc::new(AtomicUsize::new(NONE));
        // The key request is submitted here: its snapshot is the counter now.
        let submitted = epoch.load(Ordering::SeqCst);

        let actor = {
            let (epoch, port, wire) = (epoch.clone(), port.clone(), wire.clone());
            thread::spawn(move || {
                let snap = if variant == Variant::SnapshotAtDequeue {
                    epoch.load(Ordering::SeqCst)
                } else {
                    submitted
                };
                if variant == Variant::CheckBeforeLock {
                    if epoch.load(Ordering::SeqCst) != snap {
                        return;
                    }
                    let _g = port.lock().expect("port");
                    wire.store(ON, Ordering::SeqCst);
                } else {
                    let _g = port.lock().expect("port");
                    if epoch.load(Ordering::SeqCst) != snap {
                        return;
                    }
                    wire.store(ON, Ordering::SeqCst);
                }
            })
        };

        let offs: Vec<_> = (0..off_senders)
            .map(|_| {
                let (epoch, asked, port, wire) =
                    (epoch.clone(), asked.clone(), port.clone(), wire.clone());
                thread::spawn(move || {
                    asked.fetch_add(1, Ordering::SeqCst);
                    match variant {
                        Variant::NoBump => {
                            let _g = port.lock().expect("port");
                            wire.store(OFF, Ordering::SeqCst);
                        }
                        Variant::OffBypassesLock => {
                            epoch.fetch_add(1, Ordering::SeqCst);
                            match port.try_lock() {
                                Ok(_g) => wire.store(OFF, Ordering::SeqCst),
                                Err(_) => wire.store(OFF, Ordering::SeqCst),
                            }
                        }
                        _ => {
                            epoch.fetch_add(1, Ordering::SeqCst);
                            let _g = port.lock().expect("port");
                            wire.store(OFF, Ordering::SeqCst);
                        }
                    }
                })
            })
            .collect();

        actor.join().expect("actor");
        for o in offs {
            o.join().expect("off sender");
        }
        if asked.load(Ordering::SeqCst) > 0 {
            assert_eq!(
                wire.load(Ordering::SeqCst),
                OFF,
                "I1 violated: a PTT-on follows the last PTT-off"
            );
        }
    });
    runs.load(std::sync::atomic::Ordering::Relaxed)
}

// [@ANCHOR: radioctl_models_check_later_key_may_key]
/// A key request submitted AFTER the off request is a new request: it may key. (Proves the check is not "never key after any off".)
pub fn check_later_key_may_key() {
    loom::model(|| {
        let epoch = Arc::new(AtomicUsize::new(0));
        let port = Arc::new(Mutex::new(()));
        let wire = Arc::new(AtomicUsize::new(NONE));
        let off = {
            let (epoch, port, wire) = (epoch.clone(), port.clone(), wire.clone());
            thread::spawn(move || {
                epoch.fetch_add(1, Ordering::SeqCst);
                let _g = port.lock().expect("port");
                wire.store(OFF, Ordering::SeqCst);
            })
        };
        off.join().expect("off");
        let snap = epoch.load(Ordering::SeqCst);
        let actor = {
            let (epoch, port, wire) = (epoch.clone(), port.clone(), wire.clone());
            thread::spawn(move || {
                let _g = port.lock().expect("port");
                if epoch.load(Ordering::SeqCst) == snap {
                    wire.store(ON, Ordering::SeqCst);
                }
            })
        };
        actor.join().expect("actor");
        assert_eq!(wire.load(Ordering::SeqCst), ON);
    });
}
