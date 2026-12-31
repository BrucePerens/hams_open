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

use std::collections::VecDeque;
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::task::Poll;
use std::time::Duration;

use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{sleep_until, Instant};

use crate::error::{ErrorKind, RigError};
use crate::op::Op;
use crate::rig::{Freshness, RigHandle};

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
    /// Morse text is being sent through the rig's keyer and the lease is held; PTT-on was not written.
    Cw,
    /// A PTT-off is being sent until the rig confirms it.
    Unkeying,
}

// [@ANCHOR: radioctl_core_tx_actor_policy]
/// What the caller enforces about transmitting. Both checks answer `Err(reason)` to refuse.
///
/// `Owner` is who a request is made for (the relay's session owner); it travels with the request, reaches both checks and the
/// two hooks, and is `()` for a policy that has no use for it. A key request that joins one already arming is checked
/// for its own owner first, then answered with the arming one's.
pub trait TxPolicy: Send + Sync + 'static {
    /// The per-request context. [`TxHandle::key`] and [`TxHandle::send_cw`] use its default.
    type Owner: Copy + Default + Send + Sync + 'static;
    /// True when a key request that finds Morse alone being sent, or a PTT-off in flight, is refused at once (`Rejected`)
    /// instead of waiting its turn.
    fn refuses_when_busy(&self) -> bool {
        false
    }
    /// Asked before a key-on is written (revocation, band and licence, ownership, power cap, protection).
    fn check(
        &self,
        rig: &RigHandle,
        owner: Self::Owner,
    ) -> impl Future<Output = Result<(), String>> + Send;
    /// Asked about once a second while keyed; an `Err` makes the actor unkey.
    fn recheck(
        &self,
        rig: &RigHandle,
        owner: Self::Owner,
    ) -> impl Future<Output = Result<(), String>> + Send;
    /// Asked before each piece of a queued Morse message ([`TxHandle::send_cw_queued`]), the first included, and for one that
    /// rides a carrier already up.
    fn check_chunk(
        &self,
        rig: &RigHandle,
        owner: Self::Owner,
    ) -> impl Future<Output = Result<(), String>> + Send {
        self.check(rig, owner)
    }
    /// How long the rig's keyer is busy with `text`, when the caller knows (it set the keyer speed). None: the rig handle's own
    /// estimate ([`RigHandle::cw_hold`]), which assumes the slowest speed it has been told of.
    fn cw_time(&self, _owner: Self::Owner, _text: &str) -> Option<Duration> {
        None
    }
    /// Called once the first piece of a queued Morse message is with the rig's keyer.
    fn cw_started(&self, _owner: Self::Owner) -> impl Future<Output = ()> + Send {
        async {}
    }
    /// Called once for every [`TxPolicy::cw_started`], when the message is over however it ended.
    fn cw_ended(&self, _owner: Self::Owner) -> impl Future<Output = ()> + Send {
        async {}
    }
    /// Called after the lease is granted and before the PTT-on is written: what must already be in place when a carrier
    /// starts (a watchdog armed). `Err(reason)` refuses the key-on with nothing written. [`TxPolicy::ended`] follows if the
    /// key-on then fails or is abandoned. Not called for Morse.
    fn keying(&self, _owner: Self::Owner) -> impl Future<Output = Result<(), String>> + Send {
        async { Ok(()) }
    }
    /// Called once the PTT-on is written and the hold begins, before the key request is answered: the caller's own
    /// bookkeeping for a carrier (a watchdog armed, a duty meter begun). Not called for Morse.
    fn keyed(&self, _owner: Self::Owner) -> impl Future<Output = ()> + Send {
        async {}
    }
    /// Called when a key request made while keyed has keyed the carrier again: the hold is `owner`'s from now, under a new
    /// number. [`TxPolicy::keyed`] is not called again, so a time limit started there runs on from the first key-on.
    fn rekeyed(&self, _owner: Self::Owner) -> impl Future<Output = ()> + Send {
        async {}
    }
    /// Called when a PTT-off could not be confirmed (the write failed, or the radio still reports PTT on): the caller closes
    /// whatever lets it transmit. The actor keeps asking; [`TxPolicy::ended`] follows once a read shows the radio unkeyed.
    fn off_failed(&self, _owner: Self::Owner, _reason: &str) -> impl Future<Output = ()> + Send {
        async {}
    }
    /// Called once the PTT-off is confirmed, before the lease is given back, for every hold that wrote a PTT-on, and for an
    /// arming that was abandoned or whose PTT-on failed, so it must be safe without a [`TxPolicy::keying`] or
    /// [`TxPolicy::keyed`].
    fn ended(&self, _owner: Self::Owner) -> impl Future<Output = ()> + Send {
        async {}
    }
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

// [@ANCHOR: radioctl_core_tx_actor_emergency_cw_stops]
/// Counts the calls of [`stop_all_cw`]; every actor watches it.
static EMERGENCY_CW_STOPS: LazyLock<watch::Sender<u64>> = LazyLock::new(|| watch::Sender::new(0));

// [@ANCHOR: radioctl_core_tx_actor_stop_all_cw]
/// Stops the Morse of every transmit actor in the process: for an emergency path that may not be able to reach its list of
/// radios. Needs no handle and no runtime, never waits and never keys. Each actor tells its keyer to stop and ends the
/// messages queued or being sent; a PTT carrier stays up.
pub fn stop_all_cw() {
    EMERGENCY_CW_STOPS.send_modify(|n| *n += 1);
}

/// How long the actor waits between PTT-off attempts that failed.
const OFF_RETRY: Duration = Duration::from_secs(1);
/// How many read-backs one PTT-off may make when emergency commands keep abandoning them.
const OFF_READS: u32 = 4;

// [@ANCHOR: radioctl_core_tx_actor_owed]
/// A hold whose PTT-off is not yet confirmed, and what it still owes.
struct Owed<O> {
    nonce: u64,
    owner: O,
    /// The number the hold had (zero: it never had one).
    hold: u64,
    /// [`TxPolicy::ended`] is due.
    ended: bool,
    /// An attempt has failed: the policy has been told, and requests are refused rather than kept waiting.
    failed: bool,
    /// The off and read-back in flight; none while waiting for `retry_at`.
    attempt: Option<OffAttempt>,
    retry_at: Instant,
    waiters: Vec<OffWaiter>,
}

// [@ANCHOR: radioctl_core_tx_actor_off_attempt]
/// The off attempt under way: `try_off`, boxed so the actor can poll it beside its mailbox.
type OffAttempt = Pin<Box<dyn Future<Output = Result<(), RigError>> + Send>>;

// [@ANCHOR: radioctl_core_tx_actor_off_waiter]
/// Who is told how an off went.
enum OffWaiter {
    Unkey(Reply),
    Hold(oneshot::Sender<Result<bool, RigError>>),
}

impl OffWaiter {
    // [@ANCHOR: radioctl_core_tx_actor_off_waiter_answer]
    fn answer(self, off: &Result<(), RigError>) {
        match self {
            OffWaiter::Unkey(r) => drop(r.send(off.clone().map(|()| 0))),
            OffWaiter::Hold(r) => drop(r.send(off.clone().map(|()| true))),
        }
    }
}

// [@ANCHOR: radioctl_core_tx_actor_try_off]
/// One PTT-off, read back. A read-back abandoned for another emergency command (a second PTT-off or a stop-CW from an emergency
/// path) never looked at the radio, so it is made again, at most [`OFF_READS`] times in all; only an answered read confirms the off.
async fn try_off(rig: RigHandle) -> Result<(), RigError> {
    rig.set_ptt(false).await?;
    let mut read = rig.ptt(Freshness::Fresh).await;
    for _ in 1..OFF_READS {
        if !read.as_ref().is_err_and(|e| e.kind == ErrorKind::Cancelled) {
            break;
        }
        read = rig.ptt(Freshness::Fresh).await;
    }
    match read {
        Ok(read) if read.value => Err(refused("the radio still reports PTT on".to_string())),
        Ok(_) => Ok(()),
        Err(e) if e.kind == ErrorKind::Unsupported => Ok(()),
        Err(e) => Err(e),
    }
}

fn unconfirmed_off() -> RigError {
    refused("the last PTT-off is not confirmed".to_string())
}

// [@ANCHOR: radioctl_core_tx_actor_caught]
/// Runs a call into the caller's policy or lease client, so that a panic there cannot take the actor, and the only thing that
/// will unkey the rig, with it. A panic sets `broken`, which ends any hold, and is answered `None`.
async fn caught<F: Future>(broken: &AtomicBool, call: F) -> Option<F::Output> {
    let mut call = std::pin::pin!(call);
    std::future::poll_fn(move |cx| {
        match std::panic::catch_unwind(AssertUnwindSafe(|| call.as_mut().poll(cx))) {
            Ok(poll) => poll.map(Some),
            Err(_) => {
                broken.store(true, Ordering::Release);
                Poll::Ready(None)
            }
        }
    })
    .await
}

/// [`caught`] for the calls that can refuse: a panic refuses.
async fn caught_refusal(
    broken: &AtomicBool,
    call: impl Future<Output = Result<(), String>>,
) -> Result<(), String> {
    caught(broken, call)
        .await
        .unwrap_or_else(|| Err("the transmit policy panicked".to_string()))
}

fn policy_panicked() -> RigError {
    RigError::new(ErrorKind::Cancelled, "the transmit policy panicked")
}

// [@ANCHOR: radioctl_core_tx_actor_reply]
/// The answer to a request. The number is the PTT hold a key request was answered with; zero for everything else.
type Reply = oneshot::Sender<Result<u64, RigError>>;

// [@ANCHOR: radioctl_core_tx_actor_msg]
enum Msg<O> {
    Key {
        epoch: u64,
        owner: O,
        reply: Reply,
    },
    Unkey {
        reply: Reply,
    },
    Cw {
        text: String,
        epoch: u64,
        owner: O,
        reply: Reply,
    },
    CwQueued(Job<O>),
    UnkeyHold {
        hold: u64,
        reply: oneshot::Sender<Result<bool, RigError>>,
    },
    StopCw {
        reply: Reply,
    },
    Retune {
        while_keyed: bool,
        reply: oneshot::Sender<Result<RetunePermit<O>, RigError>>,
    },
    RetuneEnd,
}

// [@ANCHOR: radioctl_core_tx_actor_retune_permit]
/// The radio held for a retune, a mode change or a split change ([`TxHandle::retune`]). While it lives no key-on or Morse
/// starts and the policy is not rechecked; an unkey is served as always. Dropping it ends the retune.
pub struct RetunePermit<O = ()> {
    tx: mpsc::WeakUnboundedSender<Msg<O>>,
}

impl<O> std::fmt::Debug for RetunePermit<O> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RetunePermit")
    }
}

impl<O> Drop for RetunePermit<O> {
    // [@ANCHOR: radioctl_core_tx_actor_retune_permit_drop]
    fn drop(&mut self) {
        if let Some(tx) = self.tx.upgrade() {
            let _ = tx.send(Msg::RetuneEnd);
        }
    }
}

fn morse_stopped() -> RigError {
    RigError::new(ErrorKind::Superseded, "the Morse was stopped")
}

fn busy_morse() -> RigError {
    refused("Morse is being sent".to_string())
}

fn busy_retuning() -> RigError {
    refused("the radio is being retuned".to_string())
}

// [@ANCHOR: radioctl_core_tx_actor_kind]
/// What an arming attempt ends in: PTT-on, or Morse text for the rig's keyer.
#[derive(Clone)]
enum Kind {
    Ptt,
    Cw(String),
    /// The first piece of a queued message, checked with [`TxPolicy::check_chunk`].
    CwPiece(String),
}

// [@ANCHOR: radioctl_core_tx_actor_job]
/// A queued Morse message: what is still to be written, and who waits for its end.
struct Job<O> {
    pieces: VecDeque<String>,
    epoch: u64,
    owner: O,
    reply: Reply,
}

// [@ANCHOR: radioctl_core_tx_actor_handle]
/// A handle to a radio's transmit actor. Clone it freely; every clone talks to the same actor. When the last clone is
/// dropped the actor unkeys (if keyed) and ends.
#[derive(Clone)]
pub struct TxHandle<O = ()> {
    rig: RigHandle,
    tx: mpsc::UnboundedSender<Msg<O>>,
    state: watch::Receiver<KeyState>,
    /// The number of the PTT hold that is up (zero: none).
    held: watch::Receiver<u64>,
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
) -> TxHandle<P::Owner> {
    spawn_with(rig, policy, lease, Timing::new(recheck))
}

// [@ANCHOR: radioctl_core_tx_actor_timing]
/// The clocks of a hold (Keyed or Cw). Everything but `recheck` is optional and off in [`Timing::new`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timing {
    /// How often the policy is asked again.
    pub recheck: Duration,
    /// How often the radio is asked whether it is still there (a PTT read) while a lease is held. None: never.
    pub heartbeat: Option<Duration>,
    /// How many heartbeats in a row may go unanswered before the actor gives the radio up as dead and unkeys.
    pub heartbeat_misses: u32,
    /// The longest a lease may be held (the mode's time limit plus a margin). When it lapses the actor unkeys and keeps the
    /// lease until the off is confirmed. None: no limit here (the rig's watchdog still has its own).
    pub lease_max: Option<Duration>,
}

impl Timing {
    /// Policy rechecks only: no heartbeat, no lease limit.
    pub fn new(recheck: Duration) -> Timing {
        Timing {
            recheck,
            heartbeat: None,
            heartbeat_misses: 3,
            lease_max: None,
        }
    }
}

// [@ANCHOR: radioctl_core_tx_actor_spawn_with]
/// [`spawn`] with every clock of [`Timing`].
pub fn spawn_with<P: TxPolicy, L: LeaseClient>(
    rig: RigHandle,
    policy: P,
    lease: L,
    timing: Timing,
) -> TxHandle<P::Owner> {
    let (tx, rx) = mpsc::unbounded_channel();
    let (state_tx, state) = watch::channel(KeyState::Idle);
    let (held_tx, held) = watch::channel(0);
    let actor = Actor {
        held: held_tx,
        stops: EMERGENCY_CW_STOPS.subscribe(),
        holds: 0,
        rig: rig.clone(),
        policy,
        lease: Arc::new(lease),
        timing,
        rx,
        state: state_tx,
        nonce: 0,
        cw_until: None,
        ptt: false,
        owed: None,
        closed: false,
        broken: AtomicBool::new(false),
        later: Vec::new(),
        owner: P::Owner::default(),
        retuning: false,
        queue: VecDeque::new(),
        job: None,
        own: tx.downgrade(),
    };
    tokio::spawn(actor.run());
    TxHandle {
        rig,
        tx,
        state,
        held,
    }
}

impl<O: Copy + Default + Send + 'static> TxHandle<O> {
    // [@ANCHOR: radioctl_core_tx_actor_key]
    /// Keys the transmitter: checks the policy, takes the antenna lease, writes PTT-on. Returns `Ok(())` once the rig is
    /// keyed (or already was). A policy or lease refusal is `Rejected` with the reason; an [`TxHandle::unkey`] that came
    /// after this call was made is `Superseded`; nothing was written to the rig in either case.
    pub async fn key(&self) -> Result<(), RigError> {
        self.key_as(O::default()).await
    }

    // [@ANCHOR: radioctl_core_tx_actor_key_as]
    /// [`TxHandle::key`] for `owner`, who reaches the policy's checks and hooks.
    pub async fn key_as(&self, owner: O) -> Result<(), RigError> {
        self.key_hold_as(owner).await.map(|_| ())
    }

    // [@ANCHOR: radioctl_core_tx_actor_key_hold_as]
    /// [`TxHandle::key_as`], answering with the number of the PTT hold, for [`TxHandle::unkey_hold`].
    pub async fn key_hold_as(&self, owner: O) -> Result<u64, RigError> {
        // The off counter as of now, before anything waits (an unkey made after this makes the rig refuse the PTT-on).
        self.key_hold_at(self.rig.off_epoch(), owner).await
    }

    // [@ANCHOR: radioctl_core_tx_actor_key_hold_at]
    /// [`TxHandle::key_hold_as`] for a request that was made earlier: `epoch` is [`RigHandle::off_epoch`] as read when it
    /// arrived, so an unkey since then refuses it.
    pub async fn key_hold_at(&self, epoch: u64, owner: O) -> Result<u64, RigError> {
        let (reply, answer) = oneshot::channel();
        self.tx
            .send(Msg::Key {
                epoch,
                owner,
                reply,
            })
            .map_err(|_| gone())?;
        answer.await.map_err(|_| gone())?
    }

    // [@ANCHOR: radioctl_core_tx_actor_unkey]
    /// Unkeys. The PTT-off is submitted to the rig first, which counts as an off request at once (a key-on still waiting on
    /// the policy or the lease is then refused by the rig even before the actor sees this call), and the actor is told so
    /// it leaves Arming or Keyed. Returns `Ok` once a read shows the rig unkeyed (a rig whose PTT cannot be read is believed),
    /// and the error otherwise; the actor then goes on trying by itself. Safe in any state.
    pub async fn unkey(&self) -> Result<(), RigError> {
        let (reply, answer) = oneshot::channel();
        // A stopped actor cannot be told; the off below still goes out.
        let told = self.tx.send(Msg::Unkey { reply }).is_ok();
        let off = self.rig.set_ptt(false).await;
        if told {
            // The actor's answer is the one that was read back; ours stands for a stopped actor.
            if let Ok(confirmed) = answer.await {
                return confirmed.map(|_| ());
            }
        }
        off
    }

    // [@ANCHOR: radioctl_core_tx_actor_unkey_nowait]
    /// Tells the actor to unkey, without waiting and without a runtime: for a panic hook, a signal path or a sweep that has
    /// sent its own PTT-off and needs the hold ended. The actor sends the off again, reads it back and settles the hold.
    pub fn unkey_nowait(&self) {
        let (reply, _) = oneshot::channel();
        // A stopped actor holds nothing to end.
        let _ = self.tx.send(Msg::Unkey { reply });
    }

    // [@ANCHOR: radioctl_core_tx_actor_send_cw]
    /// Sends Morse text through the rig's keyer. It goes through the same policy check, lease and off check as a key-on: the
    /// off counter is read here, before anything waits, and an [`TxHandle::unkey`] made after that makes the rig refuse the
    /// text (`Superseded`, nothing written). Returns once the rig has the text buffered; the actor then holds the lease for
    /// the text's estimated length, or until an unkey (which also stops the Morse), and gives it back after the PTT-off.
    pub async fn send_cw(&self, text: &str) -> Result<(), RigError> {
        self.send_cw_as(O::default(), text).await
    }

    // [@ANCHOR: radioctl_core_tx_actor_send_cw_as]
    /// [`TxHandle::send_cw`] for `owner`, who reaches the policy's check.
    pub async fn send_cw_as(&self, owner: O, text: &str) -> Result<(), RigError> {
        let epoch = self.rig.off_epoch();
        let (reply, answer) = oneshot::channel();
        self.tx
            .send(Msg::Cw {
                text: text.to_string(),
                epoch,
                owner,
                reply,
            })
            .map_err(|_| gone())?;
        answer.await.map_err(|_| gone())?.map(|_| ())
    }

    // [@ANCHOR: radioctl_core_tx_actor_hold]
    /// The number of the PTT hold that is up now, if one is.
    pub fn hold(&self) -> Option<u64> {
        Some(*self.held.borrow()).filter(|h| *h != 0)
    }

    // [@ANCHOR: radioctl_core_tx_actor_unkey_hold]
    /// Unkeys only if `hold` is still the PTT hold that is up, as decided by the actor, so a late request from a timer or a
    /// gone client cannot cut a carrier someone has keyed since. `Ok(true)` once that hold's off is confirmed; `Ok(false)`
    /// with nothing written when it is not the hold that is up.
    pub async fn unkey_hold(&self, hold: u64) -> Result<bool, RigError> {
        let (reply, answer) = oneshot::channel();
        self.tx
            .send(Msg::UnkeyHold { hold, reply })
            .map_err(|_| gone())?;
        answer.await.map_err(|_| gone())?
    }

    // [@ANCHOR: radioctl_core_tx_actor_retune]
    /// Asks for the radio for a retune, a mode change or a split change, so that no key-on is checked against one frequency
    /// and written on another. `Rejected` while a key-on is arming, Morse is being sent, another permit is held, or the rig is
    /// keyed and `while_keyed` is false. An unkey in progress is waited out.
    pub async fn retune(&self, while_keyed: bool) -> Result<RetunePermit<O>, RigError> {
        let (reply, answer) = oneshot::channel();
        self.tx
            .send(Msg::Retune { while_keyed, reply })
            .map_err(|_| gone())?;
        answer.await.map_err(|_| gone())?
    }

    // [@ANCHOR: radioctl_core_tx_actor_send_cw_queued]
    /// Sends a long Morse message piece by piece, and returns when the last piece has been keyed out. A message waits its turn
    /// behind another one, a retune or a Morse hold, and rides a PTT carrier that is already up without ending it. Before each
    /// piece [`TxPolicy::check_chunk`] is asked; a refusal stops the keyer and ends the message. An unkey or
    /// [`TxHandle::stop_cw`] made after this call ends it, queued or sending (`Superseded`). Dropping the future takes it out of
    /// the queue, or ends it at the next piece; a caller that bounds the wait does so with a timeout on this.
    pub async fn send_cw_queued(&self, owner: O, pieces: Vec<String>) -> Result<(), RigError> {
        self.send_cw_queued_at(self.rig.off_epoch(), owner, pieces)
            .await
    }

    // [@ANCHOR: radioctl_core_tx_actor_send_cw_queued_at]
    /// [`TxHandle::send_cw_queued`] for a request that was made earlier, as [`TxHandle::key_hold_at`].
    pub async fn send_cw_queued_at(
        &self,
        epoch: u64,
        owner: O,
        pieces: Vec<String>,
    ) -> Result<(), RigError> {
        let (reply, answer) = oneshot::channel();
        self.tx
            .send(Msg::CwQueued(Job {
                pieces: pieces.into(),
                epoch,
                owner,
                reply,
            }))
            .map_err(|_| gone())?;
        answer.await.map_err(|_| gone())?.map(|_| ())
    }

    // [@ANCHOR: radioctl_core_tx_actor_stop_cw]
    /// Stops the Morse: the rig's keyer is told at once, and every message queued or being sent ends `Superseded`. A PTT
    /// carrier stays up.
    pub async fn stop_cw(&self) -> Result<(), RigError> {
        let (reply, answer) = oneshot::channel();
        let told = self.tx.send(Msg::StopCw { reply }).is_ok();
        let stopped = self.rig.execute(Op::StopCw).await.map(|_| ());
        if told {
            let _ = answer.await;
        }
        stopped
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

// [@ANCHOR: radioctl_core_tx_actor_actor]
struct Actor<P: TxPolicy, L> {
    rig: RigHandle,
    policy: P,
    lease: Arc<L>,
    timing: Timing,
    rx: mpsc::UnboundedReceiver<Msg<P::Owner>>,
    state: watch::Sender<KeyState>,
    nonce: u64,
    /// Morse text still being sent ends at this instant (None: no Morse in progress).
    cw_until: Option<Instant>,
    /// PTT-on was written for the current hold.
    ptt: bool,
    /// A PTT-off the radio has not confirmed; while it is there nothing keys and the lease stays out.
    owed: Option<Owed<P::Owner>>,
    /// Every handle is gone.
    closed: bool,
    /// A policy or lease call has panicked since the last request began.
    broken: AtomicBool,
    /// Requests that arrived while another was arming; served in order once the actor is Idle.
    later: Vec<Msg<P::Owner>>,
    /// Who the current hold is for.
    owner: P::Owner,
    /// A [`RetunePermit`] is out.
    retuning: bool,
    /// Queued Morse messages waiting their turn.
    queue: VecDeque<Job<P::Owner>>,
    /// The queued message being sent.
    job: Option<Job<P::Owner>>,
    /// Publishes the number of the PTT hold that is up.
    held: watch::Sender<u64>,
    /// PTT holds numbered so far.
    holds: u64,
    /// Changes when [`stop_all_cw`] is called.
    stops: watch::Receiver<u64>,
    /// For making permits without keeping the actor alive.
    own: mpsc::WeakUnboundedSender<Msg<P::Owner>>,
}

// [@ANCHOR: radioctl_core_tx_actor_drop_off]
/// An actor that dies by a panic (in code [`caught`] does not cover, such as [`TxPolicy::cw_time`]) leaves a PTT-off and a
/// stop-Morse behind, whatever it was doing: nothing else would end its carrier before the rig's watchdog. The lease is not
/// given back, because nothing has read the radio unkeyed.
impl<P: TxPolicy, L> Drop for Actor<P, L> {
    // [@ANCHOR: radioctl_core_tx_actor_drop_off_drop]
    fn drop(&mut self) {
        if !std::thread::panicking() {
            return;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let rig = self.rig.clone();
        runtime.spawn(async move {
            // Failures are the rig actor's to report (its unkey alarm); there is nobody left here to tell.
            let _ = rig.set_ptt(false).await;
            let _ = rig.execute(Op::StopCw).await;
        });
    }
}

// [@ANCHOR: radioctl_core_tx_actor_wait_for]
/// Sleeps until `at`; never, when there is none.
async fn wait_for(at: Option<Instant>) {
    match at {
        Some(t) => sleep_until(t).await,
        None => std::future::pending().await,
    }
}

// [@ANCHOR: radioctl_core_tx_actor_arm]
/// Checks, lease, then PTT-on or the Morse text, unless an off was requested since `epoch`. `keying` is set once a PTT key-on
/// has reached the policy's [`TxPolicy::keying`] hook: from then on a failure needs the policy told. `wrote` is set once the
/// PTT-on goes to the rig: from then on a failure needs a confirmed off.
#[allow(clippy::too_many_arguments)]
async fn arm<P: TxPolicy, L: LeaseClient>(
    rig: &RigHandle,
    policy: &P,
    lease: &L,
    nonce: u64,
    epoch: u64,
    owner: P::Owner,
    kind: &Kind,
    keying: &mut bool,
    wrote: &mut bool,
    broken: &AtomicBool,
) -> Result<(), RigError> {
    match kind {
        Kind::CwPiece(_) => {
            caught_refusal(broken, async { policy.check_chunk(rig, owner).await }).await
        }
        Kind::Ptt | Kind::Cw(_) => {
            caught_refusal(broken, async { policy.check(rig, owner).await }).await
        }
    }
    .map_err(refused)?;
    caught_refusal(broken, async { lease.acquire(nonce).await })
        .await
        .map_err(refused)?;
    match kind {
        Kind::Ptt => {
            *keying = true;
            caught_refusal(broken, async { policy.keying(owner).await })
                .await
                .map_err(refused)?;
            *wrote = true;
            rig.set_ptt_on_if(epoch).await
        }
        Kind::Cw(text) | Kind::CwPiece(text) => rig.send_cw_if(epoch, text).await,
    }
}

impl<P: TxPolicy, L: LeaseClient> Actor<P, L> {
    fn set(&self, s: KeyState) {
        self.state.send_replace(s);
    }

    // [@ANCHOR: radioctl_core_tx_actor_cw_hold]
    fn cw_hold(&self, owner: P::Owner, text: &str) -> Duration {
        self.policy
            .cw_time(owner, text)
            .unwrap_or_else(|| self.rig.cw_hold(text))
    }

    // [@ANCHOR: radioctl_core_tx_actor_run]
    async fn run(mut self) {
        loop {
            if self.emergency_stopped() {
                self.end_queued();
                let _ = self.rig.execute(Op::StopCw).await;
            }
            if self.owed.is_some() {
                if self.owed_turn().await {
                    continue;
                }
                break;
            }
            let msg = if !self.later.is_empty() {
                self.later.remove(0)
            } else if let Some(job) = self.next_job() {
                self.start_job(job).await;
                continue;
            } else {
                tokio::select! {
                    msg = self.rx.recv() => match msg {
                        Some(m) => m,
                        None => break,
                    },
                    Ok(()) = self.stops.changed() => {
                        // Handled at the top of the loop.
                        self.stops.mark_changed();
                        continue;
                    }
                }
            };
            match msg {
                Msg::CwQueued(job) => self.queue.push_back(job),
                Msg::UnkeyHold { reply, .. } => {
                    let _ = reply.send(Ok(false));
                }
                Msg::StopCw { reply } => {
                    self.end_queued();
                    let _ = reply.send(Ok(0));
                }
                Msg::Unkey { reply } => {
                    self.end_queued();
                    let owed = self.owe(0, false, vec![OffWaiter::Unkey(reply)]);
                    self.begin_off(owed);
                }
                Msg::Retune { reply, .. } => self.answer_retune(!self.retuning, reply),
                Msg::RetuneEnd => self.retuning = false,
                Msg::Key { reply, .. } | Msg::Cw { reply, .. } if self.retuning => {
                    let _ = reply.send(Err(busy_retuning()));
                }
                Msg::Key {
                    epoch,
                    owner,
                    reply,
                } => {
                    self.request(Kind::Ptt, epoch, owner, vec![reply], None)
                        .await;
                }
                Msg::Cw {
                    text,
                    epoch,
                    owner,
                    reply,
                } => {
                    self.request(Kind::Cw(text), epoch, owner, vec![reply], None)
                        .await;
                }
            }
        }
    }

    // [@ANCHOR: radioctl_core_tx_actor_owed_turn]
    /// One request, or one step of the off, while a PTT-off is unconfirmed. The off runs beside the mailbox. Until an attempt
    /// has failed, what would transmit or retune waits; after that it is refused. False when the actor should end: every
    /// handle is gone and so is the link.
    async fn owed_turn(&mut self) -> bool {
        let Some(owed) = self.owed.as_mut() else {
            return true;
        };
        let (failed, retry_at, hold) = (owed.failed, owed.retry_at, owed.hold);
        // What was kept waiting is refused once an attempt has failed.
        let msg = if failed && !self.later.is_empty() {
            Some(self.later.remove(0))
        } else {
            tokio::select! {
                msg = self.rx.recv(), if !self.closed => {
                    self.closed = msg.is_none();
                    msg
                }
                off = async { match owed.attempt.as_mut() {
                    Some(a) => a.await,
                    None => std::future::pending().await,
                } } => {
                    let link_gone = off.as_ref().is_err_and(|e| e.kind == ErrorKind::LinkDown);
                    self.off_done(off).await;
                    // The lease stays out: nothing has shown the radio unkeyed.
                    return !(link_gone && self.closed);
                }
                () = sleep_until(retry_at), if owed.attempt.is_none() => {
                    owed.attempt = Some(Box::pin(try_off(self.rig.clone())));
                    None
                }
            }
        };
        match msg {
            Some(Msg::Unkey { reply }) => self.join_off(OffWaiter::Unkey(reply)),
            Some(Msg::UnkeyHold { hold: named, reply }) => {
                if named != 0 && named == hold {
                    self.join_off(OffWaiter::Hold(reply));
                } else {
                    let _ = reply.send(Ok(false));
                }
            }
            Some(Msg::RetuneEnd) => self.retuning = false,
            Some(Msg::StopCw { reply }) => {
                self.end_queued();
                let _ = reply.send(Ok(0));
            }
            Some(Msg::Key { reply, .. }) if !failed && self.policy.refuses_when_busy() => {
                let _ = reply.send(Err(refused("the radio is unkeying".to_string())));
            }
            Some(m) if !failed => self.later.push(m),
            Some(Msg::Key { reply, .. } | Msg::Cw { reply, .. }) => {
                let _ = reply.send(Err(unconfirmed_off()));
            }
            Some(Msg::CwQueued(job)) => {
                let _ = job.reply.send(Err(unconfirmed_off()));
            }
            Some(Msg::Retune { reply, .. }) => {
                let _ = reply.send(Err(unconfirmed_off()));
            }
            None => {}
        }
        true
    }

    fn owe(&self, hold: u64, ended: bool, waiters: Vec<OffWaiter>) -> Owed<P::Owner> {
        Owed {
            nonce: self.nonce,
            owner: self.owner,
            hold,
            ended,
            failed: false,
            attempt: None,
            retry_at: Instant::now(),
            waiters,
        }
    }

    // [@ANCHOR: radioctl_core_tx_actor_begin_off]
    /// Starts the PTT-off that ends a hold. [`Actor::owed_turn`] finishes it while the mailbox goes on being served.
    fn begin_off(&mut self, mut owed: Owed<P::Owner>) {
        self.set(KeyState::Unkeying);
        owed.attempt = Some(Box::pin(try_off(self.rig.clone())));
        self.owed = Some(owed);
    }

    // [@ANCHOR: radioctl_core_tx_actor_join_off]
    /// Another unkey while one is outstanding: it is told the next result, and an idle wait for the retry ends now.
    fn join_off(&mut self, waiter: OffWaiter) {
        if let Some(owed) = self.owed.as_mut() {
            owed.waiters.push(waiter);
            if owed.attempt.is_none() {
                owed.attempt = Some(Box::pin(try_off(self.rig.clone())));
            }
        }
    }

    // [@ANCHOR: radioctl_core_tx_actor_off_done]
    /// Confirmed: the policy is told and the lease given back. Not confirmed: the policy hears [`TxPolicy::off_failed`] (the
    /// first time) and the off is tried again later. A rig with no PTT-off to send counts as confirmed.
    async fn off_done(&mut self, off: Result<(), RigError>) {
        let Some(mut owed) = self.owed.take() else {
            return;
        };
        let waiters = std::mem::take(&mut owed.waiters);
        match &off {
            Err(e) if e.kind != ErrorKind::Unsupported => {
                if !owed.failed {
                    owed.failed = true;
                    self.end_queued();
                    caught(&self.broken, async {
                        self.policy.off_failed(owed.owner, &e.to_string()).await
                    })
                    .await;
                }
                owed.attempt = None;
                owed.retry_at = Instant::now() + OFF_RETRY;
                self.owed = Some(owed);
            }
            _ => {
                if owed.ended {
                    caught(&self.broken, async { self.policy.ended(owed.owner).await }).await;
                }
                caught(&self.broken, async { self.lease.release(owed.nonce).await }).await;
                self.set(KeyState::Idle);
            }
        }
        for w in waiters {
            w.answer(&off);
        }
    }

    // [@ANCHOR: radioctl_core_tx_actor_next_job]
    /// The next queued message somebody still waits for, unless a retune holds the radio.
    fn next_job(&mut self) -> Option<Job<P::Owner>> {
        if self.retuning {
            return None;
        }
        while let Some(job) = self.queue.pop_front() {
            if !job.reply.is_closed() && !job.pieces.is_empty() {
                return Some(job);
            }
            if job.pieces.is_empty() {
                let _ = job.reply.send(Ok(0));
            }
        }
        None
    }

    // [@ANCHOR: radioctl_core_tx_actor_start_job]
    /// A queued message on an idle radio: arms with its first piece.
    async fn start_job(&mut self, mut job: Job<P::Owner>) {
        let Some(first) = job.pieces.pop_front() else {
            return;
        };
        let (epoch, owner) = (job.epoch, job.owner);
        self.request(Kind::CwPiece(first), epoch, owner, Vec::new(), Some(job))
            .await;
    }

    // [@ANCHOR: radioctl_core_tx_actor_ride]
    /// A queued message while a PTT carrier is up: it is written under that hold and never ends it.
    async fn ride(&mut self) {
        while self.ptt && self.job.is_none() && self.cw_until.is_none() {
            let Some(mut job) = self.next_job() else {
                return;
            };
            match self.piece(&mut job).await {
                Ok(()) => {
                    caught(&self.broken, async {
                        self.policy.cw_started(job.owner).await
                    })
                    .await;
                    self.job = Some(job);
                }
                Err(e) => {
                    let _ = job.reply.send(Err(e));
                }
            }
        }
    }

    // [@ANCHOR: radioctl_core_tx_actor_piece]
    /// Checks and writes the next piece of `job`, and times it.
    async fn piece(&mut self, job: &mut Job<P::Owner>) -> Result<(), RigError> {
        let Some(text) = job.pieces.pop_front() else {
            return Ok(());
        };
        caught_refusal(&self.broken, async {
            self.policy.check_chunk(&self.rig, job.owner).await
        })
        .await
        .map_err(refused)?;
        if self.stops.has_changed().unwrap_or(false) {
            return Err(morse_stopped());
        }
        self.rig.send_cw_if(job.epoch, &text).await?;
        self.cw_until = Some(Instant::now() + self.cw_hold(job.owner, &text));
        Ok(())
    }

    // [@ANCHOR: radioctl_core_tx_actor_finish_job]
    /// Ends the message being sent: a keyer that still has text is stopped, the policy is told, the caller answered.
    async fn finish_job(&mut self, result: Result<(), RigError>) {
        let Some(job) = self.job.take() else {
            return;
        };
        if result.is_err() {
            let _ = self.rig.execute(Op::StopCw).await;
            self.cw_until = None;
        }
        caught(&self.broken, async {
            self.policy.cw_ended(job.owner).await
        })
        .await;
        let _ = job.reply.send(result.map(|()| 0));
    }

    // [@ANCHOR: radioctl_core_tx_actor_end_queued]
    /// Answers every queued message `Superseded` (an unkey or a stop-Morse).
    fn end_queued(&mut self) {
        for job in self.queue.drain(..) {
            let _ = job.reply.send(Err(morse_stopped()));
        }
    }

    // [@ANCHOR: radioctl_core_tx_actor_answer_retune]
    fn answer_retune(
        &mut self,
        grant: bool,
        reply: oneshot::Sender<Result<RetunePermit<P::Owner>, RigError>>,
    ) {
        if !grant {
            let _ = reply.send(Err(refused("the radio is busy".to_string())));
            return;
        }
        self.retuning = true;
        // A caller that gave up drops the permit here, which ends the retune.
        let _ = reply.send(Ok(RetunePermit {
            tx: self.own.clone(),
        }));
    }

    // [@ANCHOR: radioctl_core_tx_actor_new_hold]
    fn new_hold(&mut self) {
        self.holds += 1;
        self.held.send_replace(self.holds);
    }

    // [@ANCHOR: radioctl_core_tx_actor_key_request]
    /// One key or Morse request (and any key request that joins it while Arming) through Arming, Keyed or Cw and Unkeying back
    /// to Idle. `epoch` is the off counter read when the caller submitted it.
    async fn request(
        &mut self,
        kind: Kind,
        epoch: u64,
        owner: P::Owner,
        mut waiting: Vec<Reply>,
        mut job: Option<Job<P::Owner>>,
    ) {
        self.broken.store(false, Ordering::Release);
        self.nonce += 1;
        let nonce = self.nonce;
        self.set(KeyState::Arming);
        let mut unkey_waiters: Vec<Reply> = Vec::new();
        let mut keying = false;
        let mut wrote = false;
        // The last key request that joined the arming: the hold is its owner's.
        let mut joined = None;
        let armed = {
            let attempt = arm(
                &self.rig,
                &self.policy,
                &*self.lease,
                nonce,
                epoch,
                owner,
                &kind,
                &mut keying,
                &mut wrote,
                &self.broken,
            );
            tokio::pin!(attempt);
            loop {
                tokio::select! {
                    result = &mut attempt => break Some(result),
                    // Morse being armed is abandoned; a PTT key-on goes on, and the stop is seen once it holds.
                    Ok(()) = self.stops.changed(), if !matches!(kind, Kind::Ptt) => {
                        self.stops.mark_changed();
                        break None;
                    }
                    msg = self.rx.recv() => match msg {
                        // A key that joins the arming is checked on its own, as one joining a hold is: it never gets an Ok
                        // from an arming for an owner the policy would refuse it for.
                        Some(Msg::Key { owner: joiner, reply, .. }) if matches!(kind, Kind::Ptt) => {
                            match caught_refusal(&self.broken, async { self.policy.check(&self.rig, joiner).await }).await {
                                Ok(()) => {
                                    joined = Some(joiner);
                                    waiting.push(reply);
                                }
                                Err(reason) => { let _ = reply.send(Err(refused(reason))); }
                            }
                        }
                        Some(m @ (Msg::Key { .. } | Msg::Cw { .. })) => self.later.push(m),
                        Some(Msg::Unkey { reply }) => {
                            self.queue.drain(..).for_each(|j| { let _ = j.reply.send(Err(morse_stopped())); });
                            unkey_waiters.push(reply);
                            break None;
                        }
                        Some(Msg::CwQueued(j)) => self.queue.push_back(j),
                        // The hold being armed has no number yet, so nobody can be naming it.
                        Some(Msg::UnkeyHold { reply, .. }) => {
                            let _ = reply.send(Ok(false));
                        }
                        // Morse being armed is refused by the rig (the stop moved the off counter); what waits behind it ends here.
                        Some(Msg::StopCw { reply }) => {
                            self.queue.drain(..).for_each(|j| { let _ = j.reply.send(Err(morse_stopped())); });
                            let _ = reply.send(Ok(0));
                        }
                        Some(Msg::Retune { reply, .. }) => {
                            let _ = reply.send(Err(refused("the radio is keying".to_string())));
                        }
                        Some(Msg::RetuneEnd) => self.retuning = false,
                        None => break None,
                    },
                }
            }
        };
        match armed {
            Some(Ok(())) => {
                match &kind {
                    Kind::Ptt => {
                        self.ptt = true;
                        self.owner = owner;
                        self.cw_until = None;
                        self.new_hold();
                        caught(&self.broken, async { self.policy.keyed(owner).await }).await;
                        if let Some(joiner) = joined {
                            self.owner = joiner;
                            caught(&self.broken, async { self.policy.rekeyed(joiner).await }).await;
                        }
                    }
                    Kind::Cw(text) | Kind::CwPiece(text) => {
                        self.ptt = false;
                        self.owner = owner;
                        self.cw_until = Some(Instant::now() + self.cw_hold(owner, text));
                    }
                }
                self.set(if self.ptt {
                    KeyState::Keyed
                } else {
                    KeyState::Cw
                });
                let hold = *self.held.borrow();
                let keyed = if self.broken.load(Ordering::Acquire) {
                    Err(policy_panicked())
                } else {
                    Ok(hold)
                };
                for r in waiting.drain(..) {
                    let _ = r.send(keyed.clone());
                }
                if let Some(job) = job.take() {
                    caught(&self.broken, async { self.policy.cw_started(owner).await }).await;
                    self.job = Some(job);
                }
                self.holding().await;
            }
            Some(Err(e)) => {
                // Refused or failed: the lease may have been granted before the PTT-on failed.
                for r in waiting.drain(..).chain(job.take().map(|j| j.reply)) {
                    let _ = r.send(Err(e.clone()));
                }
                // A PTT-on that reached the rig and failed, a refusal included, leaves its state unknown. `Superseded` alone
                // says nothing was written.
                if wrote && e.kind != ErrorKind::Superseded {
                    self.owner = owner;
                    let owed = self.owe(0, true, Vec::new());
                    self.begin_off(owed);
                } else {
                    if keying {
                        caught(&self.broken, async { self.policy.ended(owner).await }).await;
                    }
                    caught(&self.broken, async { self.lease.release(nonce).await }).await;
                    self.set(KeyState::Idle);
                }
            }
            None => {
                // The attempt was dropped mid-way. The off goes out so a PTT-on that was already queued is undone, and
                // Morse that was already buffered is stopped.
                self.set(KeyState::Unkeying);
                if matches!(kind, Kind::Cw(_) | Kind::CwPiece(_)) {
                    let _ = self.rig.execute(Op::StopCw).await;
                }
                self.owner = owner;
                let waiters = unkey_waiters.drain(..).map(OffWaiter::Unkey).collect();
                let owed = self.owe(0, matches!(kind, Kind::Ptt), waiters);
                self.begin_off(owed);
                let superseded = RigError::new(ErrorKind::Superseded, "unkeyed while arming");
                for r in waiting.drain(..).chain(job.take().map(|j| j.reply)) {
                    let _ = r.send(Err(superseded.clone()));
                }
            }
        }
    }

    // [@ANCHOR: radioctl_core_tx_actor_keyed]
    /// While keyed or sending Morse: answer messages, recheck the policy on a timer, read the PTT as a heartbeat (a radio that
    /// stays silent for `heartbeat_misses` beats, or says it is not keyed, ends the hold), end at `lease_max`, end by unkeying. Morse that ends on its
    /// own, with no PTT-on, just gives the lease back.
    async fn holding(&mut self) {
        let mut unkey_waiters: Vec<Reply> = Vec::new();
        let mut hold_waiter = None;
        let held_since = Instant::now();
        let mut next_check = held_since + self.timing.recheck;
        let mut next_beat = self.timing.heartbeat.map(|p| held_since + p);
        let mut misses = 0u32;
        let lease_end = self.timing.lease_max.map(|m| held_since + m);
        loop {
            if self.broken.load(Ordering::Acquire) {
                break;
            }
            if self.emergency_stopped() && self.stop_morse(true).await {
                return;
            }
            self.ride().await;
            if self.broken.load(Ordering::Acquire) {
                break;
            }
            let cw_end = self.cw_until;
            tokio::select! {
                msg = self.rx.recv() => match msg {
                    Some(Msg::Retune { while_keyed, reply }) => {
                        self.answer_retune(while_keyed && self.ptt && !self.retuning, reply);
                    }
                    Some(Msg::RetuneEnd) => self.retuning = false,
                    Some(Msg::Key { reply, .. } | Msg::Cw { reply, .. }) if self.retuning => {
                        let _ = reply.send(Err(busy_retuning()));
                    }
                    // A key while keyed keys again for whoever asked. While only Morse is sent it waits for the Morse to end.
                    Some(Msg::Key { owner, epoch, reply }) if self.ptt => {
                        let r = self.rekey(epoch, owner).await;
                        // Refused or overtaken by an off: the carrier is as it was. Any other failure of the write may
                        // have left the rig in either state, so the hold ends.
                        let lost = r.as_ref().is_err_and(|e| {
                            !matches!(e.kind, ErrorKind::Rejected | ErrorKind::Superseded)
                        });
                        let _ = reply.send(r);
                        if lost {
                            break;
                        }
                    }
                    Some(Msg::Key { reply, .. }) if self.policy.refuses_when_busy() => {
                        let _ = reply.send(Err(busy_morse()));
                    }
                    Some(m @ Msg::Key { .. }) => self.later.push(m),
                    Some(Msg::Cw { reply, .. }) if self.job.is_some() => {
                        let _ = reply.send(Err(refused("a Morse message is being sent".to_string())));
                    }
                    Some(Msg::Cw { text, epoch, owner, reply }) => {
                        let r = self.more_cw(&text, epoch, owner).await;
                        let _ = reply.send(r.map(|()| 0));
                    }
                    Some(Msg::UnkeyHold { hold, reply }) => {
                        if self.ptt && hold == *self.held.borrow() {
                            self.end_queued();
                            hold_waiter = Some(reply);
                            break;
                        }
                        let _ = reply.send(Ok(false));
                    }
                    Some(Msg::Unkey { reply }) => {
                        self.end_queued();
                        unkey_waiters.push(reply);
                        break;
                    }
                    Some(Msg::CwQueued(job)) => self.queue.push_back(job),
                    Some(Msg::StopCw { reply }) => {
                        let over = self.stop_morse(false).await;
                        let _ = reply.send(Ok(0));
                        if over {
                            return;
                        }
                    }
                    None => break,
                },
                Ok(()) = self.stops.changed() => self.stops.mark_changed(),
                () = sleep_until(next_check) => {
                    // Not judged half-way through a retune: the next beat sees where the radio ended up.
                    if !self.retuning && caught_refusal(&self.broken, async { self.policy.recheck(&self.rig, self.owner).await }).await.is_err() {
                        break;
                    }
                    next_check = Instant::now() + self.timing.recheck;
                }
                () = wait_for(next_beat) => {
                    // The heartbeat: a PTT read the radio must answer. A radio that answers that it is not keyed while we
                    // believe it is has been unkeyed by an off-only layer; one that stays silent is given up on.
                    let period = self.timing.heartbeat.unwrap_or_default();
                    match self.rig.ptt(Freshness::Fresh).await {
                        Ok(c) => {
                            misses = 0;
                            if self.ptt && !c.value {
                                break;
                            }
                        }
                        Err(e) if e.kind == ErrorKind::Unsupported => misses = 0,
                        Err(_) => {
                            misses += 1;
                            if misses >= self.timing.heartbeat_misses {
                                break;
                            }
                        }
                    }
                    next_beat = Some(Instant::now() + period);
                }
                () = wait_for(lease_end) => {
                    // The lease has been out as long as any legitimate transmission: end it.
                    break;
                }
                () = wait_for(cw_end) => {
                    // The text is over. Morse alone wrote no PTT-on, so there is nothing to unkey: the lease goes back and a key
                    // request that waited behind the Morse is served (an off of our own would count as an off request
                    // after it and cancel it). With PTT on the hold goes on.
                    self.cw_until = None;
                    if let Some(mut job) = self.job.take() {
                        let next = if job.reply.is_closed() {
                            Err(morse_stopped())
                        } else if job.pieces.is_empty() {
                            Ok(false)
                        } else {
                            self.piece(&mut job).await.map(|()| true)
                        };
                        self.job = Some(job);
                        match next {
                            Ok(true) => continue,
                            Ok(false) => self.finish_job(Ok(())).await,
                            Err(e) => self.finish_job(Err(e)).await,
                        }
                    }
                    if !self.ptt {
                        self.release_after_morse().await;
                        return;
                    }
                }
            }
        }
        let waiters = unkey_waiters.into_iter().map(OffWaiter::Unkey);
        let waiters = waiters.chain(hold_waiter.map(OffWaiter::Hold)).collect();
        self.unkeying(waiters).await;
    }

    // [@ANCHOR: radioctl_core_tx_actor_rekey]
    /// A key request while keyed: checked for its owner, PTT-on written again, and the hold becomes that owner's under a new
    /// number, so an unkey naming the old hold no longer cuts it.
    async fn rekey(&mut self, epoch: u64, owner: P::Owner) -> Result<u64, RigError> {
        caught_refusal(&self.broken, async {
            self.policy.check(&self.rig, owner).await
        })
        .await
        .map_err(refused)?;
        self.rig.set_ptt_on_if(epoch).await?;
        self.owner = owner;
        self.new_hold();
        caught(&self.broken, async { self.policy.rekeyed(owner).await })
            .await
            .ok_or_else(policy_panicked)?;
        Ok(self.holds)
    }

    // [@ANCHOR: radioctl_core_tx_actor_emergency_stopped]
    /// True once after each [`stop_all_cw`].
    fn emergency_stopped(&mut self) -> bool {
        let stopped = self.stops.has_changed().unwrap_or(false);
        if stopped {
            self.stops.borrow_and_update();
        }
        stopped
    }

    // [@ANCHOR: radioctl_core_tx_actor_stop_morse]
    /// Ends the Morse of a hold, queued or being sent; `tell_rig` when the keyer has not been told yet. True when the hold was
    /// Morse alone and so is over.
    async fn stop_morse(&mut self, tell_rig: bool) -> bool {
        self.end_queued();
        if tell_rig {
            let _ = self.rig.execute(Op::StopCw).await;
        }
        self.finish_job(Err(morse_stopped())).await;
        self.cw_until = None;
        if self.ptt {
            return false;
        }
        self.release_after_morse().await;
        true
    }

    // [@ANCHOR: radioctl_core_tx_actor_release_after_morse]
    /// Ends a hold of Morse alone: no PTT-on was written, so no PTT-off is (it would count as an off request and cancel what
    /// waits). The text armed the rig's transmit watchdog, which only the rig showing that it receives disarms: it is asked.
    /// A rig stuck transmitting says so, or says nothing, and the watchdog stays armed to unkey it.
    async fn release_after_morse(&mut self) {
        self.set(KeyState::Unkeying);
        let _ = self.rig.ptt(Freshness::Fresh).await;
        caught(&self.broken, async { self.lease.release(self.nonce).await }).await;
        self.set(KeyState::Idle);
    }

    // [@ANCHOR: radioctl_core_tx_actor_more_cw]
    /// More Morse while a hold is in progress: same policy check and off check, then the hold grows by the text's length.
    async fn more_cw(&mut self, text: &str, epoch: u64, owner: P::Owner) -> Result<(), RigError> {
        caught_refusal(&self.broken, async {
            self.policy.check(&self.rig, owner).await
        })
        .await
        .map_err(refused)?;
        self.rig.send_cw_if(epoch, text).await?;
        let from = self
            .cw_until
            .map_or_else(Instant::now, |t| t.max(Instant::now()));
        self.cw_until = Some(from + self.cw_hold(owner, text));
        if !self.ptt {
            self.set(KeyState::Cw);
        }
        Ok(())
    }

    // [@ANCHOR: radioctl_core_tx_actor_unkeying_result]
    async fn unkeying(&mut self, waiters: Vec<OffWaiter>) {
        self.set(KeyState::Unkeying);
        let sending = self.job.is_some();
        self.finish_job(Err(morse_stopped())).await;
        if self.cw_until.take().is_some() && !sending {
            // Morse still in the keyer when the hold ends early: stop it with the PTT-off.
            let _ = self.rig.execute(Op::StopCw).await;
        }
        let was_keyed = std::mem::replace(&mut self.ptt, false);
        let hold = if was_keyed { *self.held.borrow() } else { 0 };
        self.held.send_replace(0);
        let owed = self.owe(hold, was_keyed, waiters);
        self.begin_off(owed);
    }
}
