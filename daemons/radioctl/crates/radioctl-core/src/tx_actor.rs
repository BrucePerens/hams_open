// SPDX-License-Identifier: AGPL-3.0-or-later
//! The transmit actor: one owner task per radio for the key state machine, over a [`RigHandle`].
//!
//! ```text
//! Idle --Key--> Arming --policy and lease ok, PTT-on written--> Keyed --Unkey / recheck fails--> Unkeying --off confirmed--> Idle
//!   ^              |  (Unkey, refusal, lease denied: back to Idle, PTT-on never sent)
//!   +--------------+
//! ```
//!
//! The mechanism lives here; the policy does not. A [`TxPolicy`] (revocation, band and licence, ownership, power cap,
//! protection: whatever the caller enforces) is asked before the key-on and again about once a second while keyed, and a
//! [`LeaseClient`] (the owner of an external antenna switch, or [`NoLease`]) grants the antenna path before PTT-on and gets
//! it back after the PTT-off is confirmed. The off-request counter and the port critical section are the rig actor's own
//! ([`RigHandle::off_epoch`], [`RigHandle::set_ptt_on_if`]): a key request snapshots the counter when it is submitted, and
//! an unkey submitted after that makes the rig refuse the PTT-on with nothing written (I1 of
//! `docs/proposals/RELAY_RADIO_ACTOR_AND_ANTENNA_LEASES.md` in hams_com). An unkey that arrives while Arming is a state
//! change: the key-on is abandoned and the PTT-off is sent. Off-only layers (the watchdog, sweeps, a deadman) stay outside
//! and send PTT-off through the rig handle directly; they never wait for this actor.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::sleep;

use crate::error::{ErrorKind, RigError};
use crate::rig::RigHandle;

// [@ANCHOR: radioctl_core_tx_actor_key_state]
/// Where the key state machine is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyState {
    /// Not keyed, nothing asked.
    Idle,
    /// A key request is being checked, leased and written.
    Arming,
    /// PTT-on was written and the lease is held.
    Keyed,
    /// A PTT-off is being sent until the rig confirms it.
    Unkeying,
}

// [@ANCHOR: radioctl_core_tx_actor_policy]
/// What the caller enforces about transmitting. Both checks answer `Err(reason)` to refuse.
pub trait TxPolicy: Send + Sync + 'static {
    /// Asked before a key-on is written (revocation, band and licence, ownership, power cap, protection).
    fn check(&self, rig: &RigHandle) -> impl Future<Output = Result<(), String>> + Send;
    /// Asked about once a second while keyed; an `Err` makes the actor unkey.
    fn recheck(&self, rig: &RigHandle) -> impl Future<Output = Result<(), String>> + Send;
}

// [@ANCHOR: radioctl_core_tx_actor_lease_client]
/// The owner of the antenna path (an external switch's owner task). `nonce` is new for each arming attempt, so a late
/// reply to an old attempt can be told apart.
pub trait LeaseClient: Send + Sync + 'static {
    /// Asks for the antenna path before PTT-on. `Err(reason)` refuses the key-on.
    fn acquire(&self, nonce: u64) -> impl Future<Output = Result<(), String>> + Send;
    /// Returns the path. Called after the PTT-off is confirmed, and also for an attempt that was abandoned (the
    /// lease may or may not have been granted), so it must be safe for a nonce that holds nothing.
    fn release(&self, nonce: u64) -> impl Future<Output = ()> + Send;
}

// [@ANCHOR: radioctl_core_tx_actor_no_lease]
/// A radio with no external switch: the lease is always granted and nothing is held.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoLease;

impl LeaseClient for NoLease {
    async fn acquire(&self, _nonce: u64) -> Result<(), String> {
        Ok(())
    }
    async fn release(&self, _nonce: u64) {}
}

/// How long the actor waits between PTT-off attempts that failed.
const OFF_RETRY: Duration = Duration::from_secs(1);

type Reply = oneshot::Sender<Result<(), RigError>>;

enum Msg {
    Key { reply: Reply },
    Unkey { reply: Reply },
}

// [@ANCHOR: radioctl_core_tx_actor_handle]
/// A handle to a radio's transmit actor. Clone it freely; every clone talks to the same actor. When the last clone is
/// dropped the actor unkeys (if keyed) and ends.
#[derive(Clone)]
pub struct TxHandle {
    rig: RigHandle,
    tx: mpsc::UnboundedSender<Msg>,
    state: watch::Receiver<KeyState>,
}

fn refused(reason: String) -> RigError {
    RigError::new(ErrorKind::Rejected, reason)
}

fn gone() -> RigError {
    RigError::new(ErrorKind::LinkDown, "the transmit actor has stopped")
}

// [@ANCHOR: radioctl_core_tx_actor_spawn]
/// Starts the transmit actor for `rig` on the current tokio runtime. `recheck` is how often the policy is asked again while
/// keyed (about a second in production).
pub fn spawn<P: TxPolicy, L: LeaseClient>(
    rig: RigHandle,
    policy: P,
    lease: L,
    recheck: Duration,
) -> TxHandle {
    let (tx, rx) = mpsc::unbounded_channel();
    let (state_tx, state) = watch::channel(KeyState::Idle);
    let actor = Actor {
        rig: rig.clone(),
        policy,
        lease: Arc::new(lease),
        recheck,
        rx,
        state: state_tx,
        nonce: 0,
    };
    tokio::spawn(actor.run());
    TxHandle { rig, tx, state }
}

impl TxHandle {
    // [@ANCHOR: radioctl_core_tx_actor_key]
    /// Keys the transmitter: checks the policy, takes the antenna lease, writes PTT-on. Returns `Ok(())` once the rig is
    /// keyed (or already was). A policy or lease refusal is `Rejected` with the reason; an [`TxHandle::unkey`] that came
    /// after this call was made is `Superseded`; nothing was written to the rig in either case.
    pub async fn key(&self) -> Result<(), RigError> {
        let (reply, answer) = oneshot::channel();
        self.tx.send(Msg::Key { reply }).map_err(|_| gone())?;
        answer.await.map_err(|_| gone())?
    }

    // [@ANCHOR: radioctl_core_tx_actor_unkey]
    /// Unkeys. The PTT-off is submitted to the rig first, which counts as an off request at once (a key-on still waiting on
    /// the policy or the lease is then refused by the rig even before the actor sees this call), and the actor is told so
    /// it leaves Arming or Keyed. Returns when the rig has confirmed the off. Safe in any state.
    pub async fn unkey(&self) -> Result<(), RigError> {
        let (reply, answer) = oneshot::channel();
        // A stopped actor cannot be told; the off below still goes out.
        let told = self.tx.send(Msg::Unkey { reply }).is_ok();
        let off = self.rig.set_ptt(false).await;
        if told {
            // The actor's own answer carries its off result; ours already confirmed one, so a stopped actor is fine here.
            let _ = answer.await;
        }
        off
    }

    // [@ANCHOR: radioctl_core_tx_actor_state]
    /// The actor's current state.
    pub fn state(&self) -> KeyState {
        *self.state.borrow()
    }

    // [@ANCHOR: radioctl_core_tx_actor_watch]
    /// A receiver that changes whenever the state does.
    pub fn watch(&self) -> watch::Receiver<KeyState> {
        self.state.clone()
    }
}

struct Actor<P, L> {
    rig: RigHandle,
    policy: P,
    lease: Arc<L>,
    recheck: Duration,
    rx: mpsc::UnboundedReceiver<Msg>,
    state: watch::Sender<KeyState>,
    nonce: u64,
}

// [@ANCHOR: radioctl_core_tx_actor_arm]
/// Checks, lease, then PTT-on unless an off was requested since `epoch`.
async fn arm<P: TxPolicy, L: LeaseClient>(
    rig: &RigHandle,
    policy: &P,
    lease: &L,
    nonce: u64,
    epoch: u64,
) -> Result<(), RigError> {
    policy.check(rig).await.map_err(refused)?;
    lease.acquire(nonce).await.map_err(refused)?;
    rig.set_ptt_on_if(epoch).await
}

impl<P: TxPolicy, L: LeaseClient> Actor<P, L> {
    fn set(&self, s: KeyState) {
        self.state.send_replace(s);
    }

    // [@ANCHOR: radioctl_core_tx_actor_run]
    async fn run(mut self) {
        while let Some(msg) = self.rx.recv().await {
            match msg {
                Msg::Unkey { reply } => {
                    let r = self.rig.set_ptt(false).await;
                    let _ = reply.send(r);
                }
                Msg::Key { reply } => self.key(vec![reply]).await,
            }
        }
        // Every handle is gone: nothing may stay keyed.
        if *self.state.borrow() == KeyState::Keyed {
            let _ = self.unkeying_result().await;
        }
    }

    // [@ANCHOR: radioctl_core_tx_actor_key_request]
    /// One key request (and any that join it while Arming) through Arming, Keyed and Unkeying back to Idle.
    async fn key(&mut self, mut waiting: Vec<Reply>) {
        self.nonce += 1;
        let nonce = self.nonce;
        // Snapshot before any wait: the off counter as it is when the request starts being served. A request that
        // was submitted earlier and an unkey in between are covered by the unkey's own submit-time bump.
        let epoch = self.rig.off_epoch();
        self.set(KeyState::Arming);
        let mut unkey_waiters: Vec<Reply> = Vec::new();
        let armed = {
            let attempt = arm(&self.rig, &self.policy, &*self.lease, nonce, epoch);
            tokio::pin!(attempt);
            loop {
                tokio::select! {
                    result = &mut attempt => break Some(result),
                    msg = self.rx.recv() => match msg {
                        Some(Msg::Key { reply }) => waiting.push(reply),
                        Some(Msg::Unkey { reply }) => { unkey_waiters.push(reply); break None; }
                        None => break None,
                    },
                }
            }
        };
        match armed {
            Some(Ok(())) => {
                self.set(KeyState::Keyed);
                for r in waiting.drain(..) {
                    let _ = r.send(Ok(()));
                }
                self.keyed().await;
            }
            Some(Err(e)) => {
                // Refused or failed: the lease may have been granted before the PTT-on failed.
                self.lease.release(nonce).await;
                self.set(KeyState::Idle);
                for r in waiting.drain(..) {
                    let _ = r.send(Err(e.clone()));
                }
            }
            None => {
                // The attempt was dropped mid-way. The off goes out so a PTT-on that was already queued is undone.
                self.set(KeyState::Unkeying);
                let off = self.unkey_until_done().await;
                self.lease.release(nonce).await;
                self.set(KeyState::Idle);
                let superseded = RigError::new(ErrorKind::Superseded, "unkeyed while arming");
                for r in waiting.drain(..) {
                    let _ = r.send(Err(superseded.clone()));
                }
                for r in unkey_waiters.drain(..) {
                    let _ = r.send(off.clone());
                }
            }
        }
    }

    // [@ANCHOR: radioctl_core_tx_actor_keyed]
    /// While keyed: answer messages, recheck the policy on a timer, end by unkeying.
    async fn keyed(&mut self) {
        let mut unkey_waiters: Vec<Reply> = Vec::new();
        loop {
            tokio::select! {
                msg = self.rx.recv() => match msg {
                    // A key while keyed is already satisfied.
                    Some(Msg::Key { reply }) => { let _ = reply.send(Ok(())); }
                    Some(Msg::Unkey { reply }) => { unkey_waiters.push(reply); break; }
                    None => break,
                },
                () = sleep(self.recheck) => {
                    if self.policy.recheck(&self.rig).await.is_err() {
                        break;
                    }
                }
            }
        }
        let off = self.unkeying_result().await;
        for r in unkey_waiters {
            let _ = r.send(off.clone());
        }
    }

    // [@ANCHOR: radioctl_core_tx_actor_unkeying_result]
    async fn unkeying_result(&mut self) -> Result<(), RigError> {
        self.set(KeyState::Unkeying);
        let off = self.unkey_until_done().await;
        self.lease.release(self.nonce).await;
        self.set(KeyState::Idle);
        off
    }

    // [@ANCHOR: radioctl_core_tx_actor_unkey_until_done]
    /// PTT-off, repeated until the rig confirms it. A rig that never answers is the watchdog's and the lease expiry's
    /// concern; the actor keeps asking and keeps the lease meanwhile.
    async fn unkey_until_done(&self) -> Result<(), RigError> {
        loop {
            match self.rig.set_ptt(false).await {
                Ok(()) => return Ok(()),
                Err(e) if e.kind == ErrorKind::LinkDown => return Err(e),
                Err(_) => sleep(OFF_RETRY).await,
            }
        }
    }
}
