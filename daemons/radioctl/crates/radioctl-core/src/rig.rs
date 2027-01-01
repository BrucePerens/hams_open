// SPDX-License-Identifier: AGPL-3.0-or-later
//! The rig actor and its handle.
//!
//! One actor task per rig owns the transport and the protocol engine and runs commands one at a
//! time. Rigs share nothing: no global lock, no global state. The actor is spawned on a tokio
//! runtime the caller supplies; the library never creates a runtime unless the `owned-runtime`
//! feature is on and its dedicated constructor is used. The runtime needs the time driver.
//!
//! A [`RigHandle`] is `Clone + Send + Sync`. Its methods only wait on channels (the actor enforces
//! every deadline and always answers), so a handle can be used from any thread, with or without a
//! tokio runtime of its own, and from a runtime other than the actor's.
//!
//! Priorities: unkeying the transmitter goes through a separate emergency channel, is taken before
//! anything else, and abandons a command that is waiting for a reply (that command ends with
//! [`ErrorKind::Cancelled`]); ordinary commands are served in order; polling runs only when no
//! command is waiting. Every command has a deadline and ends in a typed error, never a hang.
//!
//! Transmit watchdog: from the moment the rig is keyed (by command, or seen keyed by polling or
//! transceive) or Morse is sent, the actor runs a dead-man timer of its own, independent of the
//! caller. Transmitting past [`RigOptions::max_transmit`], or past a lapse of the caller's
//! [`RigHandle::heartbeat`] when [`RigOptions::heartbeat`] is set, forces an unkey through the
//! emergency path and reports it as an [`Alarm`] event. An unkey is retried with a short backoff;
//! one that fails after every attempt is reported as [`Alarm::UnkeyFailed`] and counted, never
//! swallowed. An unkey is never refused for want of a queue slot: when the emergency queue is
//! full the request rides on the unkey already queued and gets its result.

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::task::{Context, Poll};
use std::time::Duration;

use futures_core::Stream;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::runtime::Handle;
use tokio::sync::{broadcast, mpsc, oneshot, watch, Notify};
use tokio::time::{sleep_until, timeout_at, Instant};

use crate::capability::{Capability, CapabilitySet};
use crate::description::Family;
use crate::engine::{Inbound, LineStep, ProtocolEngine, ReplyKind, Request, Stage};
use crate::error::{ErrorKind, RigError};
use crate::event::{Change, RigEvent, Source};
use crate::keyer::{AmpKey, ControlLines};
use crate::op::{Alarm, Field, Observation, Op};
use crate::poll::{PollConfig, PollEntry, PollSchedule};
use crate::scope::{FilterScopeFrame, ScopeFrame};
use crate::serial::LinkStatus;
use crate::transport::Transport;
use crate::txstate::TxState;
use crate::units::{Hz, Level, Mode, Vfo};

mod easy;
pub use easy::TransmitLease;

const TRANSCRIPT_LINES: usize = 16;
const READ_BUFFER: usize = 256;
const EMERGENCY_QUEUE: usize = 16;
const UNKEY_ATTEMPTS: u32 = 3;
const UNKEY_BACKOFF: Duration = Duration::from_millis(100);

/// The transmit time limit a rig gets when the owner sets none: three minutes.
pub const DEFAULT_MAX_TRANSMIT: Duration = Duration::from_secs(180);

// [@ANCHOR: radioctl_core_rig_rig_options]
/// Options for a rig.
#[derive(Clone)]
pub struct RigOptions {
    /// How many ordinary commands may wait in the queue.
    pub queue_capacity: usize,
    /// Deadline applied when a call does not give one.
    pub default_timeout: Duration,
    /// Polling.
    pub poll: PollConfig,
    /// Events held per async-stream subscriber before it lags.
    pub stream_capacity: usize,
    /// Scope frames held per scope-stream subscriber before it lags.
    pub scope_capacity: usize,
    /// The transport's link status, when the transport can report it
    /// ([`crate::serial::SerialLink::watch`]). The serial supervisor keeps the byte stream alive
    /// across a port loss (writes are dropped and counted, not failed), so without this the actor
    /// would never learn that the port went away or came back. With it, the actor marks the link
    /// down (and refuses commands with `LinkDown`) while the port is `Reconnecting`, and on every
    /// reopen after the first it marks the link up and unkeys the rig before serving any other
    /// command: the rig may have been keyed when the link dropped.
    pub link_watch: Option<watch::Receiver<LinkStatus>>,
    /// The longest the rig may transmit in one go before the actor unkeys it on its own
    /// ([`DEFAULT_MAX_TRANSMIT`] when the owner sets none). Measured from the moment the rig is
    /// keyed or Morse is sent; `Duration::MAX` disables the limit, which the owner must decide.
    pub max_transmit: Duration,
    /// A dead-man period: while the rig transmits, the caller must call
    /// [`RigHandle::heartbeat`] at least this often or the actor unkeys the rig. `None` (the
    /// default) relies on `max_transmit` alone. Not enforced while receiving.
    pub heartbeat: Option<Duration>,
    /// The transport's control lines, for a rig whose commands are control-line sequences
    /// ([`ProtocolEngine::encode_lines`]). `None` (the default) refuses such a command with
    /// `Unsupported`.
    pub control_lines: Option<Arc<dyn ControlLines>>,
    /// An amplifier key line that follows this rig's keying ([`AmpKey`]). `None` (the default)
    /// keys no amplifier.
    pub amp_key: Option<Arc<dyn AmpKey>>,
    /// The keyer speed assumed when estimating how long a `SendCw` lasts
    /// ([`DEFAULT_CW_WPM`], the slowest a keyer is usually set, when the owner sets none). Set it
    /// to the speed the rig's keyer is really at; a higher figure than the real one shortens the
    /// time the keying lock is held and so is unsafe. A slower keyer speed the rig has reported or
    /// accepted (`Level::KeyerSpeed`) lengthens the estimate; a faster one never shortens it.
    pub cw_wpm: u32,
    /// Time added to the estimate for the rig's break-in hang time ([`DEFAULT_CW_HANG`]).
    pub cw_hang: Duration,
}

/// The keyer speed assumed for a `SendCw` when none is configured.
pub const DEFAULT_CW_WPM: u32 = 5;
/// The break-in hang time added to a `SendCw` estimate when none is configured.
pub const DEFAULT_CW_HANG: Duration = Duration::from_secs(1);
/// Dit lengths charged for one character: the longest (a zero, five dashes) with its gaps.
const CW_DITS_PER_CHAR: u32 = 22;

/// True for the errors that mean the rig was never given the command: refused before it was
/// queued or by the rig itself.
fn refused_unsent(kind: ErrorKind) -> bool {
    matches!(
        kind,
        ErrorKind::Rejected
            | ErrorKind::Unsupported
            | ErrorKind::TransmitGateClosed
            | ErrorKind::TransmitFrequencyUnknown
            | ErrorKind::Superseded
            | ErrorKind::QueueFull
    )
}

// [@ANCHOR: radioctl_core_rig_cw_duration]
/// A conservative estimate of how long the rig keys for `text` sent at `wpm` (one dit is 1.2 s
/// divided by the speed): every character is charged as the longest one, plus `hang`.
pub fn cw_duration(text: &str, wpm: u32, hang: Duration) -> Duration {
    let dit = Duration::from_millis(1200) / wpm.max(1);
    let chars = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
    dit.saturating_mul(CW_DITS_PER_CHAR.saturating_mul(chars))
        .saturating_add(hang)
}

impl Default for RigOptions {
    fn default() -> RigOptions {
        RigOptions {
            queue_capacity: 64,
            default_timeout: Duration::from_secs(2),
            poll: PollConfig::default(),
            stream_capacity: 64,
            scope_capacity: 16,
            link_watch: None,
            max_transmit: DEFAULT_MAX_TRANSMIT,
            heartbeat: None,
            control_lines: None,
            amp_key: None,
            cw_wpm: DEFAULT_CW_WPM,
            cw_hang: DEFAULT_CW_HANG,
        }
    }
}

// [@ANCHOR: radioctl_core_rig_transmit_permit]
/// Proof that someone decided transmitting is allowed on one rig. There is no bool shortcut.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransmitPermit {
    granted_by: String,
}

impl TransmitPermit {
    // [@ANCHOR: radioctl_core_transmit_permit_new]
    /// A permit recording who granted it (an operator, an attestation, a test name).
    pub fn new(granted_by: impl Into<String>) -> TransmitPermit {
        TransmitPermit {
            granted_by: granted_by.into(),
        }
    }

    // [@ANCHOR: radioctl_core_transmit_permit_granted_by]
    /// Who granted the permit.
    pub fn granted_by(&self) -> &str {
        &self.granted_by
    }
}

// [@ANCHOR: radioctl_core_rig_freshness]
/// How fresh a read must be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Freshness {
    /// Any cached value, however old; asks the rig only if nothing is cached.
    Cached,
    /// A cached value no older than the duration.
    MaxAge(Duration),
    /// Always asks the rig.
    Fresh,
}

// [@ANCHOR: radioctl_core_rig_cached]
/// A value with the age of the information.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cached<T> {
    /// The value.
    pub value: T,
    /// Time since the rig last reported it.
    pub age: Duration,
}

// [@ANCHOR: radioctl_core_rig_rig_stats]
/// Counters of one rig.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RigStats {
    /// Commands that succeeded.
    pub commands_ok: u64,
    /// Commands that failed.
    pub commands_failed: u64,
    /// Commands abandoned for an emergency command.
    pub preempted: u64,
    /// Polls issued.
    pub polls: u64,
    /// Polls of the transmit state run ahead of a queued command because none had been done for
    /// `PollConfig::ptt_reserve` (counted in `polls` too).
    pub reserved_polls: u64,
    /// Observations the rig sent on its own.
    pub unsolicited: u64,
    /// Replies that arrived after their command had been given up: matched to that command by
    /// order (`absorb`), or, when no request is outstanding, counted as such on a rig without
    /// the `Transceive` capability. They never slow polling.
    pub late_replies: u64,
    /// Late replies that fitted the command then waiting and would have been taken for its
    /// answer without the order rule (`absorb`): matched to the abandoned command instead.
    pub stale_replies: u64,
    /// Times a normal command waited for an abandoned command's late reply before being written.
    pub stale_drains: u64,
    /// Received bytes no frame could be made of.
    pub unrecognised: u64,
    /// Events produced.
    pub events: u64,
    /// Events a stream subscriber missed because it lagged.
    pub stream_lagged: u64,
    /// Scope frames published.
    pub scope_frames: u64,
    /// Scope frames a stream subscriber missed because it lagged.
    pub scope_lagged: u64,
    /// Filter-scope frames published.
    pub filter_scope_frames: u64,
    /// Filter-scope frames a stream subscriber missed because it lagged.
    pub filter_scope_lagged: u64,
    /// Unkeys the transmit watchdog forced (time limit or heartbeat lapse).
    pub watchdog_unkeys: u64,
    /// Unkeys the actor tried on its own and could not complete: the rig may be on the air.
    pub unkey_failures: u64,
    /// Unkeys that found the emergency queue full and rode on the one already queued.
    pub unkeys_coalesced: u64,
}

// [@ANCHOR: radioctl_core_rig_counters]
#[derive(Default)]
struct Counters {
    commands_ok: AtomicU64,
    commands_failed: AtomicU64,
    preempted: AtomicU64,
    polls: AtomicU64,
    reserved_polls: AtomicU64,
    unsolicited: AtomicU64,
    late_replies: AtomicU64,
    stale_replies: AtomicU64,
    stale_drains: AtomicU64,
    unrecognised: AtomicU64,
    events: AtomicU64,
    stream_lagged: AtomicU64,
    scope_frames: AtomicU64,
    scope_lagged: AtomicU64,
    filter_scope_frames: AtomicU64,
    filter_scope_lagged: AtomicU64,
    watchdog_unkeys: AtomicU64,
    unkey_failures: AtomicU64,
    unkeys_coalesced: AtomicU64,
}

// [@ANCHOR: radioctl_core_rig_cache_entry]
struct CacheEntry {
    value: Observation,
    at: Instant,
}

// [@ANCHOR: radioctl_core_rig_shared]
struct Shared {
    id: String,
    frequency_limits: (Hz, Hz),
    capabilities: CapabilitySet,
    ptt_unframed: bool,
    cache: Mutex<HashMap<Field, CacheEntry>>,
    gate: AtomicBool,
    permit: Mutex<Option<TransmitPermit>>,
    link_up: AtomicBool,
    emergency_pending: AtomicUsize,
    emergency_wake: Notify,
    /// Unkeys that found the emergency queue full; answered with the next unkey's result.
    unkey_waiters: Mutex<Vec<oneshot::Sender<Reply>>>,
    /// Milliseconds since `epoch` of the last heartbeat.
    last_heartbeat: AtomicU64,
    /// Woken by every heartbeat so the actor recomputes its watchdog deadline.
    heartbeat_wake: Notify,
    epoch: Instant,
    events: broadcast::Sender<RigEvent>,
    scope: broadcast::Sender<ScopeFrame>,
    filter_scope: broadcast::Sender<FilterScopeFrame>,
    counters: Counters,
    default_timeout: Duration,
    cw_wpm: u32,
    cw_hang: Duration,
    amp_key: Option<Arc<dyn AmpKey>>,
    /// Counts the `StopCw` commands the rig has accepted; a held keying lock ends when it moves.
    cw_stops: watch::Sender<u64>,
    /// Counts the unkeys and stop-Morse commands requested of this rig (see [`RigHandle::off_epoch`]).
    off_epoch: AtomicU64,
}

fn guard<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

// [@ANCHOR: radioctl_core_rig_reply]
type Reply = Result<Option<Observation>, RigError>;

// [@ANCHOR: radioctl_core_rig_command]
struct Command {
    op: Op,
    deadline: Instant,
    source: Source,
    /// A transmit command's off-epoch snapshot; the actor refuses it if the epoch has moved.
    if_epoch: Option<u64>,
    reply: oneshot::Sender<Reply>,
}

// [@ANCHOR: radioctl_core_rig_senders]
struct Senders {
    normal: mpsc::Sender<Command>,
    emergency: mpsc::Sender<Command>,
}

// [@ANCHOR: radioctl_core_rig_rig_handle]
/// A handle to a running rig. Clone it freely; every clone talks to the same actor.
#[derive(Clone)]
pub struct RigHandle {
    shared: Arc<Shared>,
    senders: Arc<Senders>,
}

// [@ANCHOR: radioctl_core_rig_spawn]
/// Spawns the actor for `engine` over `transport` on `runtime`.
///
/// The runtime must have its time driver enabled. The actor ends when every handle is dropped.
pub fn spawn<E: ProtocolEngine, T: Transport>(
    runtime: &Handle,
    engine: E,
    transport: T,
    options: RigOptions,
) -> Result<RigHandle, RigError> {
    let description = engine.description();
    let id = description.id.clone();
    let capabilities = description.capabilities.clone();
    let ptt_unframed = description.family == Family::YaesuLegacy;
    let frequency_limits = description.frequency_limits();
    let (events, _) = broadcast::channel(options.stream_capacity.max(1));
    let (scope, _) = broadcast::channel(options.scope_capacity.max(1));
    let (filter_scope, _) = broadcast::channel(options.scope_capacity.max(1));
    let shared = Arc::new(Shared {
        id,
        frequency_limits,
        capabilities,
        ptt_unframed,
        cache: Mutex::new(HashMap::new()),
        gate: AtomicBool::new(false),
        permit: Mutex::new(None),
        link_up: AtomicBool::new(true),
        emergency_pending: AtomicUsize::new(0),
        emergency_wake: Notify::new(),
        unkey_waiters: Mutex::new(Vec::new()),
        last_heartbeat: AtomicU64::new(0),
        heartbeat_wake: Notify::new(),
        epoch: Instant::now(),
        events,
        scope,
        filter_scope,
        counters: Counters::default(),
        default_timeout: options.default_timeout,
        cw_wpm: options.cw_wpm,
        cw_hang: options.cw_hang,
        amp_key: options.amp_key,
        cw_stops: watch::channel(0).0,
        off_epoch: AtomicU64::new(0),
    });
    let (normal_tx, normal_rx) = mpsc::channel(options.queue_capacity.max(1));
    let (emergency_tx, emergency_rx) = mpsc::channel(EMERGENCY_QUEUE);
    let poll = PollSchedule::for_capabilities(&shared.capabilities, &options.poll, Instant::now());
    let actor = Actor {
        engine,
        transport,
        shared: Arc::clone(&shared),
        normal: normal_rx,
        emergency: emergency_rx,
        poll,
        transcript: VecDeque::new(),
        outstanding: VecDeque::new(),
        command_seq: 0,
        epoch: shared.epoch,
        buffer: [0u8; READ_BUFFER],
        last_write: None,
        keyed_since: None,
        max_transmit: options.max_transmit,
        heartbeat: options.heartbeat,
        ptt_reserve: options.poll.ptt_reserve,
        link_watch: options.link_watch,
        control_lines: options.control_lines,
        link_generation: 0,
        session_opened: false,
    };
    runtime.spawn(actor.run());
    Ok(RigHandle {
        shared,
        senders: Arc::new(Senders {
            normal: normal_tx,
            emergency: emergency_tx,
        }),
    })
}

// [@ANCHOR: radioctl_core_rig_spawn_current]
/// Like [`spawn`], on the runtime of the calling task. Fails if there is none.
pub fn spawn_current<E: ProtocolEngine, T: Transport>(
    engine: E,
    transport: T,
    options: RigOptions,
) -> Result<RigHandle, RigError> {
    let runtime = Handle::try_current()
        .map_err(|e| RigError::new(ErrorKind::Unsupported, format!("no tokio runtime: {e}")))?;
    spawn(&runtime, engine, transport, options)
}

// [@ANCHOR: radioctl_core_rig_owned_rig]
/// A rig together with the small runtime that runs it.
#[cfg(feature = "owned-runtime")]
pub struct OwnedRig {
    /// The rig's handle.
    pub handle: RigHandle,
    runtime: tokio::runtime::Runtime,
}

#[cfg(feature = "owned-runtime")]
impl OwnedRig {
    // [@ANCHOR: radioctl_core_rig_owned_shutdown]
    /// Stops the runtime without waiting for tasks. Call from outside any async context.
    pub fn shutdown(self) {
        self.runtime.shutdown_background();
    }
}

#[cfg(feature = "owned-runtime")]
// [@ANCHOR: radioctl_core_rig_spawn_with_owned_runtime]
/// Builds a one-worker runtime of its own and spawns the rig on it. For `radioctld` and the C
/// ABI; library users should pass their runtime to [`spawn`] instead.
pub fn spawn_with_owned_runtime<E: ProtocolEngine, T: Transport>(
    make_transport: impl FnOnce() -> T,
    engine: E,
    options: RigOptions,
) -> Result<OwnedRig, RigError> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_time()
        .thread_name("radioctl-rig")
        .build()
        .map_err(|e| RigError::new(ErrorKind::LinkDown, format!("runtime: {e}")))?;
    let transport = {
        let _entered = runtime.enter();
        make_transport()
    };
    let handle = spawn(runtime.handle(), engine, transport, options)?;
    Ok(OwnedRig { handle, runtime })
}

impl RigHandle {
    // [@ANCHOR: radioctl_core_handle_id]
    /// The rig's identifier.
    pub fn id(&self) -> &str {
        &self.shared.id
    }

    // [@ANCHOR: radioctl_core_handle_capabilities]
    /// What the rig can do.
    pub fn capabilities(&self) -> &CapabilitySet {
        &self.shared.capabilities
    }

    // [@ANCHOR: radioctl_core_handle_ptt_unframed]
    /// Whether the rig's PTT read is a single unframed byte, so a corrupted byte can read as
    /// "unkeyed" with nothing to reject it (the legacy Yaesu FT-817 family). A consumer that
    /// permits something on "unkeyed" must read twice before it believes it.
    pub fn ptt_unframed(&self) -> bool {
        self.shared.ptt_unframed
    }

    // [@ANCHOR: radioctl_core_handle_open_gate]
    /// Opens the transmit gate for this rig only. It starts closed.
    pub fn open_transmit_gate(&self, permit: TransmitPermit) {
        *guard(&self.shared.permit) = Some(permit);
        self.shared.gate.store(true, Ordering::Release);
    }

    // [@ANCHOR: radioctl_core_handle_close_gate]
    /// Closes the transmit gate. Transmit commands still queued are refused when they run.
    pub fn close_transmit_gate(&self) {
        self.shared.gate.store(false, Ordering::Release);
        *guard(&self.shared.permit) = None;
    }

    // [@ANCHOR: radioctl_core_handle_gate_state]
    /// Who opened the gate, or `None` while it is closed.
    pub fn transmit_permit(&self) -> Option<TransmitPermit> {
        if self.shared.gate.load(Ordering::Acquire) {
            guard(&self.shared.permit).clone()
        } else {
            None
        }
    }

    // [@ANCHOR: radioctl_core_handle_stats]
    /// A snapshot of the counters.
    pub fn stats(&self) -> RigStats {
        let c = &self.shared.counters;
        RigStats {
            commands_ok: c.commands_ok.load(Ordering::Relaxed),
            commands_failed: c.commands_failed.load(Ordering::Relaxed),
            preempted: c.preempted.load(Ordering::Relaxed),
            polls: c.polls.load(Ordering::Relaxed),
            reserved_polls: c.reserved_polls.load(Ordering::Relaxed),
            unsolicited: c.unsolicited.load(Ordering::Relaxed),
            late_replies: c.late_replies.load(Ordering::Relaxed),
            stale_replies: c.stale_replies.load(Ordering::Relaxed),
            stale_drains: c.stale_drains.load(Ordering::Relaxed),
            unrecognised: c.unrecognised.load(Ordering::Relaxed),
            events: c.events.load(Ordering::Relaxed),
            stream_lagged: c.stream_lagged.load(Ordering::Relaxed),
            scope_frames: c.scope_frames.load(Ordering::Relaxed),
            scope_lagged: c.scope_lagged.load(Ordering::Relaxed),
            filter_scope_frames: c.filter_scope_frames.load(Ordering::Relaxed),
            filter_scope_lagged: c.filter_scope_lagged.load(Ordering::Relaxed),
            watchdog_unkeys: c.watchdog_unkeys.load(Ordering::Relaxed),
            unkey_failures: c.unkey_failures.load(Ordering::Relaxed),
            unkeys_coalesced: c.unkeys_coalesced.load(Ordering::Relaxed),
        }
    }

    // [@ANCHOR: radioctl_core_handle_heartbeat]
    /// Proves the caller is alive. With [`RigOptions::heartbeat`] set, a keyed rig whose caller
    /// stops calling this is unkeyed by the actor once the period lapses. Cheap: one atomic store.
    pub fn heartbeat(&self) {
        let millis = Instant::now()
            .saturating_duration_since(self.shared.epoch)
            .as_millis();
        self.shared
            .last_heartbeat
            .store(u64::try_from(millis).unwrap_or(u64::MAX), Ordering::Release);
        self.shared.heartbeat_wake.notify_one();
    }

    // [@ANCHOR: radioctl_core_handle_link_up]
    /// False once the transport has failed.
    pub fn link_up(&self) -> bool {
        self.shared.link_up.load(Ordering::Acquire)
    }

    // [@ANCHOR: radioctl_core_handle_events]
    /// The status-change stream, starting now: a `futures_core::Stream<Item = RigEvent>`. Spawn
    /// a task on your own runtime to consume it; see [`EventStream`] for lag behaviour.
    pub fn events(&self) -> EventStream {
        EventStream {
            rx: Some(self.shared.events.subscribe()),
            pending: None,
            shared: Arc::downgrade(&self.shared),
            lagged: 0,
            done: false,
        }
    }

    // [@ANCHOR: radioctl_core_handle_scope_frames]
    /// A stream of the rig's scope sweeps, starting now. Frames have a stream of their own
    /// (not the status-change events): a subscriber that falls behind skips frames and the miss
    /// is counted in `scope_lagged`. The rig sends sweeps once `Op::SetScopeOutput(true)` has run.
    pub fn scope_frames(&self) -> ScopeStream {
        ScopeStream {
            rx: self.shared.scope.subscribe(),
            shared: Arc::downgrade(&self.shared),
        }
    }

    // [@ANCHOR: radioctl_core_handle_filter_scope_frames]
    /// A stream of the rig's filter-scope sweeps, starting now; separate from the band scope's
    /// stream, with its own lag count in `filter_scope_lagged`. A rig that has no filter scope
    /// never sends any.
    pub fn filter_scope_frames(&self) -> FilterScopeStream {
        FilterScopeStream {
            rx: self.shared.filter_scope.subscribe(),
            shared: Arc::downgrade(&self.shared),
        }
    }

    // [@ANCHOR: radioctl_core_handle_cached]
    /// The cached value of a field with its age, without touching the rig.
    pub fn cached(&self, field: Field) -> Option<Cached<Observation>> {
        let cache = guard(&self.shared.cache);
        cache.get(&field).map(|e| Cached {
            value: e.value,
            age: Instant::now().saturating_duration_since(e.at),
        })
    }

    // [@ANCHOR: radioctl_core_handle_execute]
    /// Runs a command with the default deadline.
    pub async fn execute(&self, op: Op) -> Reply {
        self.execute_within(op, self.shared.default_timeout).await
    }

    // [@ANCHOR: radioctl_core_handle_execute_within]
    /// Runs a command that must finish within `timeout`. Unkeying the transmitter takes the
    /// emergency path. The call waits only on a channel; the actor enforces the deadline.
    pub async fn execute_within(&self, op: Op, timeout: Duration) -> Reply {
        self.run(op, timeout, Source::Api, None).await
    }

    // [@ANCHOR: radioctl_core_handle_execute_from]
    /// Like [`RigHandle::execute_within`], recording `source` on the events the command causes
    /// (the protocol splitter passes [`Source::Splitter`]). Same queue, same gates, same priority.
    pub async fn execute_from(&self, op: Op, timeout: Duration, source: Source) -> Reply {
        self.run(op, timeout, source, None).await
    }

    // [@ANCHOR: radioctl_core_handle_off_epoch]
    /// The off epoch: how many unkeys and stop-Morse commands have been requested of this rig,
    /// counted when they are submitted (before they are queued) and when the actor unkeys on its
    /// own (fail closed, watchdog). A caller that means to transmit reads it before it starts
    /// waiting on anything, and passes it to [`RigHandle::execute_if_epoch`], which makes the
    /// actor refuse the command if an off came after the read.
    pub fn off_epoch(&self) -> u64 {
        self.shared.off_epoch.load(Ordering::Acquire)
    }

    // [@ANCHOR: radioctl_core_handle_execute_if_epoch]
    /// Runs a transmit command only if no unkey or stop-Morse was requested since `epoch` was read
    /// from [`RigHandle::off_epoch`]. The actor makes the check right before it writes, so a
    /// command that was queued, or that waited on spacing, behind an unkey is dropped with
    /// [`ErrorKind::Superseded`] and nothing is written. The actor is the only writer to the port,
    /// so no lock is needed around the comparison.
    pub async fn execute_if_epoch(
        &self,
        op: Op,
        timeout: Duration,
        source: Source,
        epoch: u64,
    ) -> Reply {
        self.run(op, timeout, source, Some(epoch)).await
    }

    // [@ANCHOR: radioctl_core_handle_set_ptt_on_if]
    /// Keys the transmitter unless an off was requested since `epoch` (see
    /// [`RigHandle::execute_if_epoch`]).
    pub async fn set_ptt_on_if(&self, epoch: u64) -> Result<(), RigError> {
        self.execute_if_epoch(
            Op::SetPtt(true),
            self.shared.default_timeout,
            Source::Api,
            epoch,
        )
        .await
        .map(|_| ())
    }

    // [@ANCHOR: radioctl_core_handle_send_cw_if]
    /// Sends Morse text unless an off was requested since `epoch` (see
    /// [`RigHandle::execute_if_epoch`]).
    pub async fn send_cw_if(&self, epoch: u64, text: &str) -> Result<(), RigError> {
        self.execute_if_epoch(
            Op::SendCw(text.to_string()),
            self.shared.default_timeout,
            Source::Api,
            epoch,
        )
        .await
        .map(|_| ())
    }

    // [@ANCHOR: radioctl_core_handle_run]
    /// The one path a command takes. A command that transmits holds the shared keying lock
    /// ([`crate::tx_switch::keying`]) from before it is queued. For `SendCw` the rig's answer
    /// only means the text is buffered, and no CAT protocol this crate speaks reports the keyer
    /// idle (the PTT read does not show internal-keyer CW on every rig), so the lock stays held
    /// after the answer for [`cw_duration`] of the text, or until a `StopCw` is accepted. An error
    /// that is not a definite refusal (a timeout) holds it the same way: the text may be buffered.
    async fn run(&self, op: Op, timeout: Duration, source: Source, if_epoch: Option<u64>) -> Reply {
        let keying = if op.transmits() {
            Some(crate::tx_switch::keying().await)
        } else {
            None
        };
        let cw_hold = match &op {
            Op::SendCw(text) => Some(cw_duration(text, self.cw_wpm(), self.shared.cw_hang)),
            _ => None,
        };
        let is_stop = matches!(op, Op::StopCw);
        let is_unkey = op.is_unkey();
        let is_cw = matches!(op, Op::SendCw(_));
        let shared = Arc::clone(&self.shared);
        // The amplifier is keyed before the rig is (never later than RF) and, if the command is
        // refused, released again; the rig's own unkey is what releases it otherwise.
        // With the gate closed the actor refuses the command, so the amplifier is left alone.
        let mut asserted = false;
        if keying.is_some() && shared.gate.load(Ordering::Acquire) {
            if let Some(amp) = &shared.amp_key {
                if let Err(e) = amp.set_key(true).await {
                    let _ = amp.set_key(false).await;
                    return Err(e);
                }
                asserted = true;
            }
        }
        self.prime_tx_state(&op).await;
        let receiver = match self.submit(op, timeout, source, if_epoch) {
            Ok(receiver) => receiver,
            Err(e) => {
                if asserted {
                    release_amp_key(&shared).await;
                }
                return Err(e);
            }
        };
        let linkdown = || Err(RigError::new(ErrorKind::LinkDown, "rig actor stopped"));
        let Some(keying) = keying else {
            let reply = receiver.await.unwrap_or_else(|_| linkdown());
            if is_stop && reply.is_ok() {
                self.shared.cw_stops.send_modify(|n| *n = n.wrapping_add(1));
            }
            // Released only once the rig is known to be unkeyed: a failed unkey leaves the
            // amplifier keyed, as the rig may still be on the air.
            if is_unkey && reply.is_ok() {
                release_amp_key(&shared).await;
            }
            return reply;
        };
        // Once queued the command runs whether or not the caller still waits (a client that hung
        // up, a timeout around this call), so the lock is held by a task of its own and not by this
        // future, which the caller may drop.
        let (tx, rx) = oneshot::channel();
        tokio::spawn(async move {
            let reply = receiver.await.unwrap_or_else(|_| linkdown());
            // An error that is not a definite refusal (a timeout, a lost link, garbled bytes) may
            // still have left the text buffered in the rig, so it holds the lock like an answer.
            let sent = reply
                .as_ref()
                .map_or_else(|e| !refused_unsent(e.kind), |_| true);
            // Subscribed after the answer: a stop accepted before it came before this text went
            // out (a stop jumps the queue) and must not end its hold. One accepted between the
            // answer and here is missed, which only holds the lock longer.
            let mut stops = shared.cw_stops.subscribe();
            let _ = tx.send(reply);
            if !sent && asserted {
                // The rig never got the command: nothing is on the air for the amplifier.
                release_amp_key(&shared).await;
            }
            if let (true, Some(hold)) = (sent, cw_hold) {
                // The guard lives until the estimate is over or a stop is accepted.
                let _keying = keying;
                tokio::select! {
                    () = tokio::time::sleep(hold) => {}
                    _ = stops.changed() => {}
                }
            }
            if sent && is_cw && asserted {
                // The text is over (or stopped): the amplifier follows the rig's keyer.
                release_amp_key(&shared).await;
            }
        });
        rx.await.unwrap_or_else(|_| linkdown())
    }

    // [@ANCHOR: radioctl_core_handle_cw_hold]
    /// How long the rig's keyer is taken to be busy with `text` (the estimate [`RigHandle::send_cw_if`] holds the keying lock
    /// for): [`cw_duration`] at the speed the rig is believed to be keying at.
    pub fn cw_hold(&self, text: &str) -> Duration {
        cw_duration(text, self.cw_wpm(), self.shared.cw_hang)
    }

    // [@ANCHOR: radioctl_core_handle_cw_wpm]
    /// The speed the hold estimate assumes: the configured one, or the keyer speed the rig last
    /// reported or accepted when that is slower (a slower keyer lasts longer, so the lock must).
    fn cw_wpm(&self) -> u32 {
        let keyer = self
            .cached(Field::Level(Level::KeyerSpeed))
            .and_then(|c| match c.value {
                Observation::Level(_, wpm) if wpm > 0 => Some(u32::from(wpm)),
                _ => None,
            });
        keyer.map_or(self.shared.cw_wpm, |k| k.min(self.shared.cw_wpm))
    }

    // [@ANCHOR: radioctl_core_handle_prime_tx_state]
    /// Before a transmit-capable command with the gate open, reads whatever the transmit-frequency
    /// derivation lacks (never a value already cached), so the actor's fail-closed check
    /// ([`ErrorKind::TransmitFrequencyUnknown`]) refuses only when the rig could not be read.
    /// Errors are ignored here: the actor's check is the one that refuses.
    async fn prime_tx_state(&self, op: &Op) {
        if op.transmits() && self.shared.gate.load(Ordering::Acquire) {
            // Boxed: the reads below go through `execute`, which calls this function.
            let _ = Box::pin(self.tx_state(Freshness::Cached)).await;
        }
    }

    // [@ANCHOR: radioctl_core_handle_submit]
    fn submit(
        &self,
        op: Op,
        timeout: Duration,
        source: Source,
        if_epoch: Option<u64>,
    ) -> Result<oneshot::Receiver<Reply>, RigError> {
        if !self.shared.capabilities.has(op.required_capability()) {
            return Err(RigError::new(
                ErrorKind::Unsupported,
                format!("{op:?} is not in the rig description"),
            ));
        }
        // The one place a frequency is range-checked, for every engine and every caller.
        if let Op::SetFrequency(_, hz) = &op {
            let (min, max) = self.shared.frequency_limits;
            if *hz < min || *hz > max {
                return Err(RigError::new(
                    ErrorKind::Rejected,
                    format!(
                        "{} Hz is outside this rig's range {} to {} Hz",
                        hz.0, min.0, max.0
                    ),
                ));
            }
        }
        if op.transmits() && !self.shared.gate.load(Ordering::Acquire) {
            return Err(RigError::new(
                ErrorKind::TransmitGateClosed,
                "transmit gate is closed for this rig",
            ));
        }
        let (reply, receiver) = oneshot::channel();
        // Counted before the command is queued, so any transmit command that was snapshotted
        // earlier is refused by the actor even though this unkey jumps the queue.
        if op.is_emergency() {
            self.shared.off_epoch.fetch_add(1, Ordering::AcqRel);
        }
        let command = Command {
            op,
            deadline: deadline_after(Instant::now(), timeout),
            source,
            if_epoch,
            reply,
        };
        let sent = if command.op.is_emergency() {
            self.shared.emergency_pending.fetch_add(1, Ordering::AcqRel);
            match self.senders.emergency.try_send(command) {
                Ok(()) => {
                    self.shared.emergency_wake.notify_one();
                    Ok(())
                }
                Err(mpsc::error::TrySendError::Full(command)) if command.op.is_unkey() => {
                    // An unkey is never refused: one pending unkey is enough for everybody, so
                    // this request rides on it and is answered with its result.
                    self.shared.emergency_pending.fetch_sub(1, Ordering::AcqRel);
                    guard(&self.shared.unkey_waiters).push(command.reply);
                    self.shared
                        .counters
                        .unkeys_coalesced
                        .fetch_add(1, Ordering::Relaxed);
                    Ok(())
                }
                Err(other) => {
                    // A stop-Morse that finds the queue full is refused: the queue holds unkeys
                    // only, and each of those ends the transmission it would have stopped.
                    self.shared.emergency_pending.fetch_sub(1, Ordering::AcqRel);
                    Err(other)
                }
            }
        } else {
            self.senders.normal.try_send(command)
        };
        match sent {
            Ok(()) => Ok(receiver),
            Err(mpsc::error::TrySendError::Full(_)) => {
                Err(RigError::new(ErrorKind::QueueFull, "command queue full"))
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {
                Err(RigError::new(ErrorKind::LinkDown, "rig actor stopped"))
            }
        }
    }

    // [@ANCHOR: radioctl_core_handle_read]
    pub(crate) async fn read(
        &self,
        field: Field,
        op: Op,
        freshness: Freshness,
    ) -> Result<Cached<Observation>, RigError> {
        if let Some(cached) = self.cached(field) {
            let usable = match freshness {
                Freshness::Cached => true,
                Freshness::MaxAge(limit) => cached.age <= limit,
                Freshness::Fresh => false,
            };
            if usable {
                return Ok(cached);
            }
        }
        match self.execute(op).await? {
            Some(value) => Ok(Cached {
                value,
                age: Duration::ZERO,
            }),
            None => Err(RigError::new(
                ErrorKind::Malformed,
                "read returned no value",
            )),
        }
    }

    // [@ANCHOR: radioctl_core_handle_frequency]
    /// A VFO's frequency.
    pub async fn frequency(&self, vfo: Vfo, freshness: Freshness) -> Result<Cached<Hz>, RigError> {
        let read = self
            .read(Field::Frequency(vfo), Op::GetFrequency(vfo), freshness)
            .await?;
        match read.value {
            Observation::Frequency(_, hz) => Ok(Cached {
                value: hz,
                age: read.age,
            }),
            other => Err(RigError::new(
                ErrorKind::Malformed,
                format!("expected frequency, got {other:?}"),
            )),
        }
    }

    // [@ANCHOR: radioctl_core_handle_split]
    /// Whether the rig is in split operation.
    pub async fn split(&self, freshness: Freshness) -> Result<Cached<bool>, RigError> {
        let read = self.read(Field::Split, Op::GetSplit, freshness).await?;
        match read.value {
            Observation::Split(on) => Ok(Cached {
                value: on,
                age: read.age,
            }),
            other => Err(RigError::new(
                ErrorKind::Malformed,
                format!("expected split, got {other:?}"),
            )),
        }
    }

    // [@ANCHOR: radioctl_core_handle_tx_state]
    /// Brings the inputs of the transmit-frequency derivation up to date: split state and both
    /// VFO frequencies (the second only when the rig has one), asking the rig for what the
    /// cache lacks or, with [`Freshness::Fresh`], for everything.
    async fn tx_state(&self, freshness: Freshness) -> Result<TxState, RigError> {
        if self.capabilities().has(Capability::Split) {
            self.split(freshness).await?;
            if self.capabilities().has(Capability::SecondVfo) {
                self.frequency(Vfo::B, freshness).await?;
            }
        }
        self.frequency(Vfo::A, freshness).await?;
        Ok(TxState::from_cache(|f| self.cached(f).map(|c| c.value)))
    }

    // [@ANCHOR: radioctl_core_handle_tx_vfo]
    /// The VFO the rig transmits on: VFO B (the unselected VFO on CI-V) in split operation on
    /// most rigs, VFO A otherwise; the rig's own report where its protocol gives one.
    pub async fn tx_vfo(&self, freshness: Freshness) -> Result<Vfo, RigError> {
        Ok(self.tx_state(freshness).await?.tx_vfo())
    }

    // [@ANCHOR: radioctl_core_handle_rx_frequency]
    /// The frequency the rig receives on: VFO A, or the receive VFO the rig reports (Kenwood).
    pub async fn rx_frequency(&self, freshness: Freshness) -> Result<Hz, RigError> {
        self.tx_state(freshness)
            .await?
            .rx_frequency()
            .ok_or_else(|| RigError::new(ErrorKind::Malformed, "receive frequency unknown"))
    }

    // [@ANCHOR: radioctl_core_handle_tx_frequency]
    /// The frequency of the transmit VFO, which is the receive frequency when not split. Unlike
    /// [`RigHandle::frequency`] it never depends on which VFO the caller names.
    pub async fn tx_frequency(&self, freshness: Freshness) -> Result<Hz, RigError> {
        self.tx_state(freshness)
            .await?
            .tx_frequency()
            .ok_or_else(|| RigError::new(ErrorKind::Malformed, "transmit frequency unknown"))
    }

    // [@ANCHOR: radioctl_core_handle_active_tx_frequency]
    /// The frequency the rig transmits on now, or will when keyed, correct in split operation
    /// and while keyed. Amplifiers, tuners, antenna selectors and band decoders follow this; the
    /// status-change stream reports `Field::ActiveTxFrequency` when it changes.
    pub async fn active_tx_frequency(&self, freshness: Freshness) -> Result<Hz, RigError> {
        self.tx_state(freshness)
            .await?
            .active_tx_frequency()
            .ok_or_else(|| RigError::new(ErrorKind::Malformed, "transmit frequency unknown"))
    }

    // [@ANCHOR: radioctl_core_handle_set_frequency]
    /// Sets a VFO's frequency.
    pub async fn set_frequency(&self, vfo: Vfo, hz: Hz) -> Result<(), RigError> {
        self.execute(Op::SetFrequency(vfo, hz)).await.map(|_| ())
    }

    // [@ANCHOR: radioctl_core_handle_mode]
    /// The mode.
    pub async fn mode(&self, freshness: Freshness) -> Result<Cached<Mode>, RigError> {
        let read = self.read(Field::Mode, Op::GetMode, freshness).await?;
        match read.value {
            Observation::Mode(mode) => Ok(Cached {
                value: mode,
                age: read.age,
            }),
            other => Err(RigError::new(
                ErrorKind::Malformed,
                format!("expected mode, got {other:?}"),
            )),
        }
    }

    // [@ANCHOR: radioctl_core_handle_set_mode]
    /// Sets the mode.
    pub async fn set_mode(&self, mode: Mode) -> Result<(), RigError> {
        self.execute(Op::SetMode(mode)).await.map(|_| ())
    }

    // [@ANCHOR: radioctl_core_handle_ptt]
    /// The transmit state.
    pub async fn ptt(&self, freshness: Freshness) -> Result<Cached<bool>, RigError> {
        let read = self.read(Field::Ptt, Op::GetPtt, freshness).await?;
        match read.value {
            Observation::Ptt(on) => Ok(Cached {
                value: on,
                age: read.age,
            }),
            other => Err(RigError::new(
                ErrorKind::Malformed,
                format!("expected ptt, got {other:?}"),
            )),
        }
    }

    // [@ANCHOR: radioctl_core_handle_set_ptt]
    /// Keys (needs the transmit gate open) or unkeys (always allowed, jumps the queue).
    pub async fn set_ptt(&self, on: bool) -> Result<(), RigError> {
        self.execute(Op::SetPtt(on)).await.map(|_| ())
    }

    // [@ANCHOR: radioctl_core_handle_signal]
    /// The S-meter in raw units.
    pub async fn signal(&self, freshness: Freshness) -> Result<Cached<u16>, RigError> {
        let read = self.read(Field::Signal, Op::GetSignal, freshness).await?;
        match read.value {
            Observation::Signal(level) => Ok(Cached {
                value: level,
                age: read.age,
            }),
            other => Err(RigError::new(
                ErrorKind::Malformed,
                format!("expected signal, got {other:?}"),
            )),
        }
    }
}

// [@ANCHOR: radioctl_core_rig_scope_stream]
/// An async stream of scope sweeps.
pub struct ScopeStream {
    rx: broadcast::Receiver<ScopeFrame>,
    shared: Weak<Shared>,
}

impl ScopeStream {
    // [@ANCHOR: radioctl_core_scope_stream_next]
    /// The next sweep, or `None` once the rig has stopped. Frames missed while lagging are
    /// skipped and counted.
    pub async fn next(&mut self) -> Option<ScopeFrame> {
        loop {
            match self.rx.recv().await {
                Ok(frame) => return Some(frame),
                Err(broadcast::error::RecvError::Lagged(missed)) => {
                    if let Some(shared) = self.shared.upgrade() {
                        shared
                            .counters
                            .scope_lagged
                            .fetch_add(missed, Ordering::Relaxed);
                    }
                }
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    }
}

// [@ANCHOR: radioctl_core_rig_filter_scope_stream]
/// An async stream of filter-scope sweeps.
pub struct FilterScopeStream {
    rx: broadcast::Receiver<FilterScopeFrame>,
    shared: Weak<Shared>,
}

impl FilterScopeStream {
    // [@ANCHOR: radioctl_core_filter_scope_stream_next]
    /// The next sweep, or `None` once the rig has stopped. Frames missed while lagging are
    /// skipped and counted.
    pub async fn next(&mut self) -> Option<FilterScopeFrame> {
        loop {
            match self.rx.recv().await {
                Ok(frame) => return Some(frame),
                Err(broadcast::error::RecvError::Lagged(missed)) => {
                    if let Some(shared) = self.shared.upgrade() {
                        shared
                            .counters
                            .filter_scope_lagged
                            .fetch_add(missed, Ordering::Relaxed);
                    }
                }
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    }
}

// [@ANCHOR: radioctl_core_rig_event_recv]
type EventRecv = Pin<
    Box<
        dyn Future<
                Output = (
                    Result<RigEvent, broadcast::error::RecvError>,
                    broadcast::Receiver<RigEvent>,
                ),
            > + Send,
    >,
>;

// [@ANCHOR: radioctl_core_rig_event_stream]
/// The status changes of one rig: a `futures_core::Stream<Item = RigEvent>` backed by a tokio
/// broadcast channel. Each subscriber owns its stream and drives it from its own task, so a slow
/// or panicking subscriber never touches the actor, the unkey path or other subscribers. A
/// subscriber that falls more than `RigOptions::stream_capacity` events behind skips the oldest
/// events; the skipped count is added to `RigStats::stream_lagged` and to this stream's
/// [`EventStream::lagged`], and the stream goes on with the next event it still has. The stream
/// ends (`None`) when the rig stops.
pub struct EventStream {
    rx: Option<broadcast::Receiver<RigEvent>>,
    pending: Option<EventRecv>,
    shared: Weak<Shared>,
    lagged: u64,
    done: bool,
}

impl EventStream {
    // [@ANCHOR: radioctl_core_event_stream_poll]
    /// Polls for the next event, skipping and counting any the subscriber missed.
    fn poll_event(&mut self, cx: &mut Context<'_>) -> Poll<Option<RigEvent>> {
        loop {
            if self.done {
                return Poll::Ready(None);
            }
            if self.pending.is_none() {
                let Some(mut rx) = self.rx.take() else {
                    self.done = true;
                    return Poll::Ready(None);
                };
                self.pending = Some(Box::pin(async move {
                    let result = rx.recv().await;
                    (result, rx)
                }));
            }
            let Some(pending) = self.pending.as_mut() else {
                continue;
            };
            let (result, rx) = match pending.as_mut().poll(cx) {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(output) => output,
            };
            self.pending = None;
            self.rx = Some(rx);
            match result {
                Ok(event) => return Poll::Ready(Some(event)),
                Err(broadcast::error::RecvError::Lagged(missed)) => {
                    self.lagged = self.lagged.saturating_add(missed);
                    // A weak reference: a stream must not keep the broadcast sender alive, or it
                    // would never see the rig stop.
                    if let Some(shared) = self.shared.upgrade() {
                        shared
                            .counters
                            .stream_lagged
                            .fetch_add(missed, Ordering::Relaxed);
                    }
                }
                Err(broadcast::error::RecvError::Closed) => {
                    self.done = true;
                    return Poll::Ready(None);
                }
            }
        }
    }

    // [@ANCHOR: radioctl_core_event_stream_next]
    /// The next event, or `None` once the rig has stopped. Cancel-safe: dropping the future
    /// loses no event. Events missed while lagging are skipped and counted.
    pub async fn next(&mut self) -> Option<RigEvent> {
        std::future::poll_fn(|cx| self.poll_event(cx)).await
    }

    // [@ANCHOR: radioctl_core_event_stream_lagged]
    /// Events this subscriber has missed because it fell behind, in total.
    pub fn lagged(&self) -> u64 {
        self.lagged
    }
}

impl Stream for EventStream {
    type Item = RigEvent;

    // [@ANCHOR: radioctl_core_event_stream_poll_next]
    /// `Stream::poll_next`: the next event, skipping and counting any the subscriber missed.
    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<RigEvent>> {
        self.get_mut().poll_event(cx)
    }
}

// [@ANCHOR: radioctl_core_rig_wait]
enum Wait {
    Done(Reply),
    TimedOut,
    Preempted,
    LinkDown(String),
}

// [@ANCHOR: radioctl_core_rig_release_amp_key]
/// Releases the rig's amplifier key line, if it has one. A release that fails is not reported
/// here: the line stays asserted, which is the safe side (never released under RF), and the next
/// unkey tries again.
async fn release_amp_key(shared: &Shared) {
    if let Some(amp) = &shared.amp_key {
        let _ = amp.set_key(false).await;
    }
}

// [@ANCHOR: radioctl_core_rig_drive_lines]
/// Sets each line of `steps` in order and holds as the step says; stops with `Timeout` when
/// `limit` has passed between two steps (the next sequence starts by putting the lines idle).
fn drive_lines(
    lines: &dyn ControlLines,
    steps: &[LineStep],
    limit: Duration,
) -> Result<(), RigError> {
    let started = std::time::Instant::now();
    for step in steps {
        if started.elapsed() >= limit {
            return Err(RigError::new(
                ErrorKind::Timeout,
                "control-line sequence did not finish before the deadline",
            ));
        }
        lines.set_control(step.line, step.asserted)?;
        if !step.hold.is_zero() {
            std::thread::sleep(step.hold);
        }
    }
    Ok(())
}

// [@ANCHOR: radioctl_core_rig_actor]
struct Actor<E, T> {
    engine: E,
    transport: T,
    shared: Arc<Shared>,
    normal: mpsc::Receiver<Command>,
    emergency: mpsc::Receiver<Command>,
    poll: PollSchedule,
    transcript: VecDeque<String>,
    epoch: Instant,
    buffer: [u8; READ_BUFFER],
    last_write: Option<Instant>,
    /// When the rig was last seen going from receive to transmit; `None` while receiving.
    keyed_since: Option<Instant>,
    max_transmit: Duration,
    heartbeat: Option<Duration>,
    /// [`PollConfig::ptt_reserve`].
    ptt_reserve: Duration,
    /// The transport's link status, when it has one ([`RigOptions::link_watch`]).
    link_watch: Option<watch::Receiver<LinkStatus>>,
    /// The control lines for engines whose commands are line sequences.
    control_lines: Option<Arc<dyn ControlLines>>,
    /// The `generation` of the last `Connected` status seen; 0 before the first.
    link_generation: u32,
    /// The open or restore requests have been written (once per actor start).
    session_opened: bool,
    /// Requests written whose reply has not been seen: the current command's and those of
    /// commands abandoned (timed out, preempted) whose answer may still arrive. Oldest first,
    /// the order the rig answers in.
    outstanding: VecDeque<Outstanding>,
    /// Identifies one `run_command` or fail-closed unkey (its retries share it).
    command_seq: u64,
}

// [@ANCHOR: radioctl_core_rig_outstanding]
/// A request on the wire whose reply has not been seen.
struct Outstanding {
    kind: ReplyKind,
    seq: u64,
    /// After this a reply is no longer expected: the entry is dropped so that an answer the rig
    /// never gives cannot eat a later command's reply for ever.
    expires: Instant,
}

/// How long after its write a request's reply is still expected, in reply timeouts: the one
/// the command waited, and one more for a late answer.
const STALE_WINDOW_TIMEOUTS: u32 = 2;

impl<E: ProtocolEngine, T: Transport> Actor<E, T> {
    // [@ANCHOR: radioctl_core_actor_run]
    async fn run(mut self) {
        // A status that changed before the actor started (the port was lost during spawn) is
        // not an edge the watch would deliver: look once.
        self.link_status_changed().await;
        self.open_session().await;
        loop {
            let due = self.poll.next_due();
            let link = self.shared.link_up.load(Ordering::Acquire);
            let watchdog = self.watchdog_due();
            let shared = Arc::clone(&self.shared);
            let has_watch = self.link_watch.is_some();
            tokio::select! {
                biased;
                command = self.emergency.recv() => match command {
                    Some(command) => {
                        self.shared.emergency_pending.fetch_sub(1, Ordering::AcqRel);
                        self.serve(command, false).await;
                    }
                    None => break,
                },
                changed = link_changed(self.link_watch.as_mut()), if has_watch => {
                    if changed {
                        self.link_status_changed().await;
                    } else {
                        // The supervisor is gone: the link will not come back.
                        self.link_watch = None;
                        self.link_down("link status watch closed");
                    }
                }
                _ = wait_until(watchdog) => self.watchdog_fire().await,
                _ = shared.heartbeat_wake.notified(), if watchdog.is_some() => {}
                command = self.normal.recv() => match command {
                    Some(command) => {
                        self.poll_reserved().await;
                        self.serve(command, true).await;
                    }
                    None => break,
                },
                read = self.transport.read(&mut self.buffer), if link => match read {
                    Ok(n) if n > 0 => {
                        let data = self.buffer.get(..n).unwrap_or(&[]).to_vec();
                        self.log("RX", &data);
                        self.ingest(&data);
                    }
                    Ok(_) => self.link_down("end of stream"),
                    Err(error) => self.link_down(&error.to_string()),
                },
                _ = wait_until(due), if link => self.poll_once().await,
            }
        }
        self.unkey_on_stop().await;
    }

    // [@ANCHOR: radioctl_core_actor_link_status_changed]
    /// Applies the transport's current link status. `Reconnecting` and `Closed` take the link
    /// down (every command is refused with `LinkDown`, reported once as [`Alarm::LinkDown`]).
    /// `Connected` with a generation the actor has not seen brings the link up; when it is a
    /// reopen (generation above the first seen), the rig is unkeyed through the fail-closed path
    /// before any queued command is served, because the rig may have been keyed when the port
    /// was lost and nothing could unkey it meanwhile. The unkey comes first, then the event
    /// [`Alarm::LinkRestored`], so a subscriber that reacts to the event finds the rig unkeyed.
    async fn link_status_changed(&mut self) {
        let status = match self.link_watch.as_mut() {
            Some(watch) => watch.borrow_and_update().clone(),
            None => return,
        };
        match status {
            LinkStatus::Connected { generation, .. } => {
                let first = self.link_generation == 0;
                if generation == self.link_generation {
                    return;
                }
                self.link_generation = generation;
                let was_up = self.shared.link_up.swap(true, Ordering::AcqRel);
                if first && was_up {
                    return;
                }
                self.transcript
                    .push_back(format!("LINK UP generation {generation}"));
                self.unkey_fail_closed("link restored", Source::Api).await;
                self.session_opened = true;
                self.restore_session().await;
                self.alarm(Alarm::LinkRestored, Source::Api);
            }
            LinkStatus::Reconnecting { last_error, .. } => {
                self.link_down(&format!("port lost: {last_error}"));
            }
            LinkStatus::Closed => self.link_down("serial supervisor closed"),
        }
    }

    // [@ANCHOR: radioctl_core_actor_restore_session]
    /// Writes the requests the engine returns from [`ProtocolEngine::link_restored`] (session
    /// setup the rig forgot with the old link), once each, in order. Not retried and never
    /// transmitting: a request that fails is noted in the transcript and the rest still go,
    /// because the unkey has already been done and the link may be down again. Runs inside the
    /// restore step, so no queued command is served in front of it.
    async fn restore_session(&mut self) {
        let requests = self.engine.link_restored();
        self.write_session_requests(requests).await;
    }

    // [@ANCHOR: radioctl_core_actor_open_session]
    /// Once, as the actor starts with the link up: writes the requests the engine returns from
    /// [`ProtocolEngine::open_requests`] (an Icom PCR is powered on and told to stop its automatic
    /// updates here), before any queued command is served. Nothing is sent when the link was
    /// down at the start or a restore already set the session up. A write that fails takes the
    /// link down (every command then answers `LinkDown`), so a failed open does not hang.
    async fn open_session(&mut self) {
        if self.session_opened || !self.shared.link_up.load(Ordering::Acquire) {
            return;
        }
        self.session_opened = true;
        let requests = self.engine.open_requests();
        self.write_session_requests(requests).await;
    }

    // [@ANCHOR: radioctl_core_actor_write_session_requests]
    /// Writes session requests once each, in order, waiting for the reply the request names.
    async fn write_session_requests(&mut self, requests: Vec<Request>) {
        let timeout = self.engine.description().timing.timeout;
        for request in requests {
            if !self.shared.link_up.load(Ordering::Acquire) {
                break;
            }
            let until = deadline_after(Instant::now(), timeout);
            match timeout_at(until, self.transport.write_all(&request.bytes)).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => {
                    self.link_down(&error.to_string());
                    break;
                }
                Err(_) => {
                    self.transcript
                        .push_back("SESSION RESTORE write timed out".to_string());
                    continue;
                }
            }
            self.last_write = Some(Instant::now());
            self.log("TX", &request.bytes);
            let seq = self.next_seq();
            self.note_written(request.reply, seq, timeout);
            if request.reply != ReplyKind::None {
                let _ = self
                    .await_reply(request.reply, seq, until, Source::Api, false)
                    .await;
            }
        }
    }

    // [@ANCHOR: radioctl_core_actor_unkey_on_stop]
    /// The last handle is gone: a rig that may be transmitting (its cache says keyed, or its
    /// gate was open) is unkeyed before the actor ends, so a dropped handle never leaves RF on
    /// the air. Best effort: the result goes to the transcript, there is nobody left to tell.
    async fn unkey_on_stop(&mut self) {
        let keyed = matches!(
            guard(&self.shared.cache).get(&Field::Ptt).map(|e| e.value),
            Some(Observation::Ptt(true))
        );
        if keyed || self.shared.gate.load(Ordering::Acquire) {
            self.unkey_fail_closed("actor stopping", Source::Api).await;
        }
    }

    // [@ANCHOR: radioctl_core_actor_watchdog_due]
    /// When the transmit watchdog fires, while the rig transmits: the earlier of the transmit
    /// time limit and the lapse of the caller's heartbeat (counted from the later of the last
    /// heartbeat and the moment of keying, so a caller that keys and then beats is not tripped
    /// by the time before it keyed).
    fn watchdog_due(&self) -> Option<Instant> {
        let keyed = self.keyed_since?;
        let limit = deadline_after(keyed, self.max_transmit);
        let Some(period) = self.heartbeat else {
            return Some(limit);
        };
        let beat = deadline_after(
            self.epoch,
            Duration::from_millis(self.shared.last_heartbeat.load(Ordering::Acquire)),
        );
        Some(limit.min(deadline_after(beat.max(keyed), period)))
    }

    // [@ANCHOR: radioctl_core_actor_watchdog_fire]
    /// The watchdog lapsed: report why, unkey through the fail-closed path, and disarm. A rig
    /// still seen keyed afterwards (the unkey failed, or the operator keyed again) re-arms it.
    async fn watchdog_fire(&mut self) {
        let Some(keyed) = self.keyed_since.take() else {
            return;
        };
        let alarm = if Instant::now() >= deadline_after(keyed, self.max_transmit) {
            Alarm::TransmitTimeout
        } else {
            Alarm::HeartbeatLapsed
        };
        self.shared
            .counters
            .watchdog_unkeys
            .fetch_add(1, Ordering::Relaxed);
        self.alarm(alarm, Source::Watchdog);
        let why = match alarm {
            Alarm::TransmitTimeout => "transmit time limit reached",
            Alarm::HeartbeatLapsed => "caller heartbeat lapsed",
            Alarm::UnkeyFailed => "unkey failed",
            Alarm::LinkDown => "link down",
            Alarm::LinkRestored => "link restored",
        };
        self.unkey_fail_closed(why, Source::Watchdog).await;
    }

    // [@ANCHOR: radioctl_core_actor_alarm]
    /// Emits an alarm event attributed to `source` (the watchdog, or the caller whose unkey
    /// failed). Alarms are never deduplicated and never cached.
    fn alarm(&mut self, alarm: Alarm, source: Source) {
        self.transcript.push_back(format!("ALARM {alarm:?}"));
        self.emit(RigEvent {
            rig: self.shared.id.clone(),
            source,
            changes: vec![Change {
                field: Field::Alarm,
                old: None,
                new: Observation::Alarm(alarm),
            }],
        });
    }

    // [@ANCHOR: radioctl_core_actor_unkey_fail_closed]
    /// Writes an unkey to the rig and waits for its answer within the engine's timeout, not
    /// preemptible, up to `UNKEY_ATTEMPTS` times with a short backoff. Used when the outcome of
    /// a transmit command is unknown, when the watchdog fires and when the actor stops. An
    /// unkey that cannot be done (every attempt unanswered or refused, link down, no command
    /// for it) is counted and reported as [`Alarm::UnkeyFailed`], never dropped silently.
    async fn unkey_fail_closed(&mut self, why: &str, source: Source) {
        // The actor's own unkey is an off like any other: a transmit command issued before it
        // must not key the rig again behind it.
        self.shared.off_epoch.fetch_add(1, Ordering::AcqRel);
        self.transcript
            .push_back(format!("FAIL CLOSED unkey: {why}"));
        let unkey = Op::SetPtt(false);
        let staged = if self.shared.capabilities.has(Capability::SetPtt) {
            self.engine.encode_stages(&unkey).ok().flatten()
        } else {
            None
        };
        if let Some(stages) = staged {
            // A timed unkey sequence: runs every stage; its own failure is the alarm below.
            let far = deadline_after(Instant::now(), Duration::from_secs(60));
            let done = self.write_stages(&stages, far, true, None).await.is_none();
            if done {
                self.apply_set(&unkey, source);
                release_amp_key(&self.shared).await;
            } else {
                self.shared
                    .counters
                    .unkey_failures
                    .fetch_add(1, Ordering::Relaxed);
                self.alarm(Alarm::UnkeyFailed, source);
            }
            return;
        }
        let request = if self.shared.capabilities.has(Capability::SetPtt) {
            self.engine.encode(&Op::SetPtt(false)).ok()
        } else {
            None
        };
        let timeout = self.engine.description().timing.timeout;
        let mut done = false;
        let seq = self.next_seq();
        if let Some(request) = request {
            for attempt in 0..UNKEY_ATTEMPTS {
                if !self.shared.link_up.load(Ordering::Acquire) {
                    break;
                }
                if attempt > 0 {
                    sleep_until(deadline_after(Instant::now(), UNKEY_BACKOFF * attempt)).await;
                }
                let until = deadline_after(Instant::now(), timeout);
                match timeout_at(until, self.transport.write_all(&request.bytes)).await {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => {
                        self.link_down(&error.to_string());
                        break;
                    }
                    Err(_) => continue,
                }
                self.last_write = Some(Instant::now());
                self.log("TX", &request.bytes);
                self.note_written(request.reply, seq, timeout);
                done = request.reply == ReplyKind::None
                    || matches!(
                        self.await_reply(request.reply, seq, until, source, false)
                            .await,
                        Wait::Done(Ok(_))
                    );
                if done {
                    break;
                }
            }
        }
        if done {
            self.apply_set(&Op::SetPtt(false), source);
            release_amp_key(&self.shared).await;
        } else {
            self.shared
                .counters
                .unkey_failures
                .fetch_add(1, Ordering::Relaxed);
            self.alarm(Alarm::UnkeyFailed, source);
        }
    }

    fn now(&self) -> Duration {
        Instant::now().saturating_duration_since(self.epoch)
    }

    // [@ANCHOR: radioctl_core_actor_link_down]
    /// The transport failed: every later command is refused with `LinkDown`, and the loss is
    /// reported once as [`Alarm::LinkDown`] (a keyed rig whose link drops is on the air with no
    /// way to unkey it by command, which the operator must hear about at once).
    fn link_down(&mut self, why: &str) {
        let was_up = self.shared.link_up.swap(false, Ordering::AcqRel);
        self.transcript.push_back(format!("LINK DOWN {why}"));
        if was_up {
            self.alarm(Alarm::LinkDown, Source::Api);
        }
    }

    // [@ANCHOR: radioctl_core_actor_log]
    fn log(&mut self, direction: &str, bytes: &[u8]) {
        let hex: Vec<String> = bytes.iter().map(|b| format!("{b:02x}")).collect();
        self.transcript
            .push_back(format!("{direction} {}", hex.join(" ")));
        while self.transcript.len() > TRANSCRIPT_LINES {
            self.transcript.pop_front();
        }
    }

    fn tail(&self) -> Vec<String> {
        self.transcript.iter().cloned().collect()
    }

    // [@ANCHOR: radioctl_core_actor_require_known_tx_frequency]
    /// Refuses a transmit-capable command while the frequency the rig would transmit on is not
    /// known from the rig's own reports: the split state (on a rig with split) and the transmit
    /// VFO's frequency must both be in the cache. Fail closed; [`RigHandle`] reads them before it
    /// submits such a command, so a caller that goes through the handle is refused only when the
    /// rig could not be read.
    fn require_known_tx_frequency(&self) -> Result<(), RigError> {
        let split_capable = self.shared.capabilities.has(Capability::Split);
        let state = TxState::from_cache(|f| guard(&self.shared.cache).get(&f).map(|e| e.value));
        match state.known_for_transmit(split_capable) {
            Some(_) => Ok(()),
            None => Err(self.error(
                ErrorKind::TransmitFrequencyUnknown,
                "the frequency the rig would transmit on is not known (split state or transmit VFO frequency unread)",
            )),
        }
    }

    fn error(&self, kind: ErrorKind, detail: &str) -> RigError {
        RigError::new(kind, detail.to_string()).with_transcript(self.tail())
    }

    // [@ANCHOR: radioctl_core_actor_serve]
    async fn serve(&mut self, command: Command, may_preempt: bool) {
        let result = self
            .run_command(
                &command.op,
                command.deadline,
                command.source,
                may_preempt,
                command.if_epoch,
            )
            .await;
        let counter = if result.is_ok() {
            &self.shared.counters.commands_ok
        } else {
            &self.shared.counters.commands_failed
        };
        counter.fetch_add(1, Ordering::Relaxed);
        if let Err(error) = &result {
            if error.kind == ErrorKind::Cancelled {
                self.shared
                    .counters
                    .preempted
                    .fetch_add(1, Ordering::Relaxed);
            }
        }
        if command.op.is_unkey() {
            // An unkey a caller asked for and the rig did not take (timed out, refused, link
            // down) leaves the rig possibly on the air: count and report it, whatever the
            // caller does with its own copy of the result. A failed stop-Morse is the caller's
            // alone: it is not an unkey and nobody rides on it.
            if result.is_err() {
                self.shared
                    .counters
                    .unkey_failures
                    .fetch_add(1, Ordering::Relaxed);
                self.alarm(Alarm::UnkeyFailed, command.source);
            }
            let waiters: Vec<_> = guard(&self.shared.unkey_waiters).drain(..).collect();
            for waiter in waiters {
                let _ = waiter.send(result.clone());
            }
        }
        let _ = command.reply.send(result);
    }

    // [@ANCHOR: radioctl_core_actor_run_line_steps]
    /// Drives a control-line sequence on the transport's lines, one step at a time, holding as
    /// the step says. No bytes are written and no reply is expected, so the command is complete
    /// with the last step. Refused for a transmitting op and when the transport has no control
    /// lines; a step that fails or a deadline that passes stops the sequence where it is (the
    /// next sequence starts by putting the lines in their idle state).
    async fn run_line_steps(
        &mut self,
        op: &Op,
        steps: &[LineStep],
        deadline: Instant,
        source: Source,
    ) -> Reply {
        if op.transmits() {
            return Err(self.error(
                ErrorKind::Unsupported,
                "a control-line sequence never carries a transmit command",
            ));
        }
        let Some(lines) = self.control_lines.clone() else {
            return Err(self.error(
                ErrorKind::Unsupported,
                "this transport has no control lines to drive",
            ));
        };
        if !self.shared.link_up.load(Ordering::Acquire) {
            return Err(self.error(ErrorKind::LinkDown, "transport is down"));
        }
        // The line calls are system calls (a USB adapter takes about a millisecond each), so the
        // sequence runs on a blocking thread and never stalls the runtime. The deadline is
        // checked between steps on that thread.
        let limit = deadline.saturating_duration_since(Instant::now());
        let owned = steps.to_vec();
        let ran = tokio::task::spawn_blocking(move || drive_lines(lines.as_ref(), &owned, limit))
            .await
            .unwrap_or_else(|_| {
                Err(RigError::new(
                    ErrorKind::LinkDown,
                    "the control-line task failed",
                ))
            });
        if let Err(error) = ran {
            if error.kind == ErrorKind::LinkDown {
                self.link_down(&error.to_string());
            }
            return Err(error);
        }
        self.transcript
            .push_back(format!("LINES {} steps", steps.len()));
        self.apply_set(op, source);
        Ok(None)
    }

    // [@ANCHOR: radioctl_core_actor_write_stages]
    /// Writes a timed sequence: each stage's bytes, then its wait. A keying sequence (`keep_going`
    /// false) stops at the first failed write or passed deadline; an unkey (`keep_going`) ignores
    /// the deadline, gives each write the rig's timeout and runs every stage whatever happens.
    /// Returns the first error.
    async fn write_stages(
        &mut self,
        stages: &[Stage],
        deadline: Instant,
        keep_going: bool,
        if_epoch: Option<u64>,
    ) -> Option<RigError> {
        let write_timeout = self.engine.description().timing.timeout;
        let mut first: Option<RigError> = None;
        for stage in stages {
            let limit = if keep_going {
                deadline_after(Instant::now(), write_timeout)
            } else {
                deadline
            };
            if let Err(error) = self.check_epoch(if_epoch) {
                return Some(error);
            }
            if !keep_going && Instant::now() >= limit {
                return Some(self.error(
                    ErrorKind::Timeout,
                    "timed sequence did not finish before the deadline",
                ));
            }
            let failure = match timeout_at(limit, self.transport.write_all(&stage.bytes)).await {
                Ok(Ok(())) => {
                    self.last_write = Some(Instant::now());
                    self.log("TX", &stage.bytes);
                    None
                }
                Ok(Err(error)) => {
                    self.link_down(&error.to_string());
                    Some(self.error(ErrorKind::LinkDown, &error.to_string()))
                }
                Err(_) => Some(self.error(ErrorKind::Timeout, "write did not finish in time")),
            };
            if let Some(error) = failure {
                first.get_or_insert(error);
                if !keep_going {
                    break;
                }
            }
            if !stage.wait.is_zero() {
                sleep_until(deadline_after(Instant::now(), stage.wait)).await;
            }
        }
        first
    }

    // [@ANCHOR: radioctl_core_actor_run_stages]
    /// Runs a timed sequence for `op` (the transmit gate was checked by `run_command`). If a
    /// key-on sequence fails part way, the rig may be half keyed (relays moved), so it unkeys
    /// fail-closed.
    async fn run_stages(
        &mut self,
        op: &Op,
        stages: &[Stage],
        deadline: Instant,
        source: Source,
        if_epoch: Option<u64>,
    ) -> Reply {
        if let Some(error) = self
            .write_stages(stages, deadline, op.is_unkey(), if_epoch)
            .await
        {
            if op.transmits() {
                self.unkey_fail_closed("timed key-on sequence failed", source)
                    .await;
            }
            return Err(error);
        }
        self.apply_set(op, source);
        Ok(None)
    }

    // [@ANCHOR: radioctl_core_actor_check_epoch]
    /// Refuses a transmit command whose caller's snapshot is older than the rig's off epoch. Called
    /// at the start of a command and again right before the write, because the actor can wait
    /// (spacing, the stale-reply drain) between the two. An unkey requested meanwhile has already
    /// bumped the epoch from the handle, so no lock is involved.
    fn check_epoch(&self, if_epoch: Option<u64>) -> Result<(), RigError> {
        match if_epoch {
            Some(seen) if self.shared.off_epoch.load(Ordering::Acquire) != seen => Err(self.error(
                ErrorKind::Superseded,
                "an unkey was requested after this transmit command was issued",
            )),
            _ => Ok(()),
        }
    }

    // [@ANCHOR: radioctl_core_actor_run_command]
    async fn run_command(
        &mut self,
        op: &Op,
        deadline: Instant,
        source: Source,
        may_preempt: bool,
        if_epoch: Option<u64>,
    ) -> Reply {
        self.check_epoch(if_epoch)?;
        if !self.shared.link_up.load(Ordering::Acquire) {
            return Err(self.error(ErrorKind::LinkDown, "transport is down"));
        }
        if Instant::now() >= deadline {
            return Err(self.error(ErrorKind::Timeout, "deadline passed before the command ran"));
        }
        if op.transmits() && !self.shared.gate.load(Ordering::Acquire) {
            return Err(self.error(
                ErrorKind::TransmitGateClosed,
                "transmit gate is closed for this rig",
            ));
        }
        if op.transmits() {
            self.require_known_tx_frequency()?;
        }
        // Nor while a CW message may be on the air: a break-in rig keys itself for the message
        // without a PTT command and need not report PTT, so the cached PTT can say receiving while
        // it transmits. The transmit watchdog is armed from the send until the rig is seen unkeyed.
        // A memory recall would move the transmit frequency: refused the same way.
        if matches!(
            op,
            Op::SetLevel(Level::Antenna, _) | Op::SetMemoryChannel(_)
        ) && self.keyed_since.is_some()
        {
            let what = if matches!(op, Op::SetMemoryChannel(_)) {
                "a memory channel is not recalled while the rig may be transmitting"
            } else {
                "the antenna is not changed while the rig may be transmitting"
            };
            return Err(self.error(ErrorKind::Unsupported, what));
        }
        // An antenna change moves the RF path: refused while the rig is known keyed. Some rigs
        // (the TS-890S) cannot be asked for PTT, so an unknown state is left to the caller, which
        // owns the station interlock (DESIGN decision 19; the relay refuses an unknown state too).
        // A memory recall tunes the rig to the channel: while keyed it would move the transmit
        // frequency past every band check, so it is refused the same way.
        if matches!(
            op,
            Op::SetLevel(Level::Antenna, _) | Op::SetMemoryChannel(_)
        ) && matches!(
            guard(&self.shared.cache).get(&Field::Ptt).map(|e| e.value),
            Some(Observation::Ptt(true))
        ) {
            let what = if matches!(op, Op::SetMemoryChannel(_)) {
                "a memory channel is not recalled while the rig is keyed"
            } else {
                "the antenna is not changed while the rig is keyed"
            };
            return Err(self.error(ErrorKind::Unsupported, what));
        }
        // An abandoned command's late reply is read before this command is encoded: an unframed protocol's engine knows what bytes
        // mean only by the last command it encoded.
        if !op.is_emergency() {
            match self.drain_stale(deadline, may_preempt).await {
                Some(Wait::Preempted) => {
                    return Err(
                        self.error(ErrorKind::Cancelled, "abandoned for an emergency command")
                    )
                }
                Some(Wait::LinkDown(why)) => {
                    self.link_down(&why);
                    return Err(self.error(ErrorKind::LinkDown, &why));
                }
                _ => {}
            }
        }
        if let Some(steps) = self.engine.encode_lines(op)? {
            return self.run_line_steps(op, &steps, deadline, source).await;
        }
        if let Some(stages) = self.engine.encode_stages(op)? {
            return self
                .run_stages(op, &stages, deadline, source, if_epoch)
                .await;
        }
        let request = self.engine.encode(op)?;
        let timing = self.engine.description().timing;
        let attempts = if op.transmits() {
            1
        } else {
            1 + u32::from(timing.retries)
        };
        let seq = self.next_seq();
        for _ in 0..attempts {
            // Inter-command spacing is a courtesy to the rig's parser; an emergency unkey does
            // not wait for it, so a generous `inter_command_ms` never delays getting off the air.
            // Nor does it wait for an abandoned command's late reply: a stale answer is told
            // apart by order instead (`absorb`).
            if !op.is_emergency() {
                if let Some(ready) = self.spacing(timing.inter_command, deadline) {
                    sleep_until(ready).await;
                }
                match self.drain_stale(deadline, may_preempt).await {
                    Some(Wait::Preempted) => {
                        return Err(
                            self.error(ErrorKind::Cancelled, "abandoned for an emergency command")
                        )
                    }
                    Some(Wait::LinkDown(why)) => {
                        self.link_down(&why);
                        return Err(self.error(ErrorKind::LinkDown, &why));
                    }
                    _ => {}
                }
            }
            self.check_epoch(if_epoch)?;
            match timeout_at(deadline, self.transport.write_all(&request.bytes)).await {
                Err(_) => {
                    // Part of a transmit command may already be on the wire.
                    if op.transmits() {
                        self.unkey_fail_closed("transmit command write timed out", source)
                            .await;
                    }
                    return Err(self.error(
                        ErrorKind::Timeout,
                        "write did not finish before the deadline",
                    ));
                }
                Ok(Err(error)) => {
                    self.link_down(&error.to_string());
                    return Err(self.error(ErrorKind::LinkDown, &error.to_string()));
                }
                Ok(Ok(())) => {}
            }
            self.last_write = Some(Instant::now());
            self.log("TX", &request.bytes);
            if request.reply == ReplyKind::None {
                self.apply_set(op, source);
                return Ok(None);
            }
            self.note_written(request.reply, seq, timing.timeout);
            let until = deadline.min(deadline_after(Instant::now(), timing.timeout));
            match self
                .await_reply(request.reply, seq, until, source, may_preempt)
                .await
            {
                Wait::Done(result) => {
                    if result.is_ok() {
                        self.apply_set(op, source);
                    }
                    return result;
                }
                Wait::Preempted => {
                    return Err(
                        self.error(ErrorKind::Cancelled, "abandoned for an emergency command")
                    )
                }
                Wait::LinkDown(why) => {
                    self.link_down(&why);
                    return Err(self.error(ErrorKind::LinkDown, &why));
                }
                Wait::TimedOut if Instant::now() >= deadline => break,
                Wait::TimedOut => {}
            }
        }
        // A transmit command was written and never answered: the rig may be keyed. Fail closed
        // and unkey it rather than report a timeout and leave RF on the air.
        if op.transmits() {
            self.unkey_fail_closed("transmit command not answered", source)
                .await;
        }
        Err(self.error(ErrorKind::Timeout, "no reply from the rig"))
    }

    // [@ANCHOR: radioctl_core_actor_spacing]
    /// When the next command may be written, if that is in the future.
    fn spacing(&self, gap: Duration, deadline: Instant) -> Option<Instant> {
        let last = self.last_write?;
        let ready = deadline_after(last, gap).min(deadline);
        (ready > Instant::now()).then_some(ready)
    }

    // [@ANCHOR: radioctl_core_actor_await_reply]
    async fn await_reply(
        &mut self,
        expect: ReplyKind,
        seq: u64,
        until: Instant,
        source: Source,
        may_preempt: bool,
    ) -> Wait {
        let shared = Arc::clone(&self.shared);
        // The watchdog also preempts a command that waits for a reply, so a slow radio cannot
        // hold the actor past the transmit limit.
        loop {
            let watchdog = self.watchdog_due();
            let woken = shared.emergency_wake.notified();
            let beat = shared.heartbeat_wake.notified();
            tokio::select! {
                biased;
                _ = woken, if may_preempt => {
                    if shared.emergency_pending.load(Ordering::Acquire) > 0 {
                        return Wait::Preempted;
                    }
                }
                _ = wait_until(watchdog), if may_preempt => return Wait::Preempted,
                _ = beat, if may_preempt && watchdog.is_some() => {}
                read = timeout_at(until, self.transport.read(&mut self.buffer)) => match read {
                    Err(_) => return Wait::TimedOut,
                    Ok(Err(error)) => return Wait::LinkDown(error.to_string()),
                    Ok(Ok(0)) => return Wait::LinkDown("end of stream".to_string()),
                    Ok(Ok(n)) => {
                        let data = self.buffer.get(..n).unwrap_or(&[]).to_vec();
                        self.log("RX", &data);
                        if let Some(done) = self.absorb(&data, expect, seq, source) {
                            return Wait::Done(done);
                        }
                    }
                },
            }
        }
    }

    // [@ANCHOR: radioctl_core_actor_next_seq]
    /// A fresh identity for one command (its retries share it).
    fn next_seq(&mut self) -> u64 {
        self.command_seq = self.command_seq.wrapping_add(1).max(1);
        self.command_seq
    }

    // [@ANCHOR: radioctl_core_actor_note_written]
    /// A request that expects a reply went out: remember it, so that its answer is matched to it
    /// even if it arrives after the command has been given up.
    fn note_written(&mut self, kind: ReplyKind, seq: u64, timeout: Duration) {
        if kind == ReplyKind::None {
            return;
        }
        self.prune_outstanding(Instant::now());
        self.outstanding.push_back(Outstanding {
            kind,
            seq,
            expires: deadline_after(
                Instant::now(),
                timeout.saturating_mul(STALE_WINDOW_TIMEOUTS),
            ),
        });
    }

    fn prune_outstanding(&mut self, now: Instant) {
        self.outstanding.retain(|o| o.expires > now);
    }

    // [@ANCHOR: radioctl_core_actor_claim_reply]
    /// Which request a reply answers: the oldest outstanding one it fits, because the rig answers
    /// in the order it was asked. `None` when nothing waited for it (transceive, a reply to a
    /// request forgotten as expired). An Ack fits an Ack request, an observation its field, and
    /// a Nak any request.
    fn claim_reply(&mut self, inbound: &Inbound) -> Option<u64> {
        self.prune_outstanding(Instant::now());
        let fits = |o: &Outstanding| match inbound {
            Inbound::Ack => o.kind == ReplyKind::Ack,
            Inbound::Nak => true,
            Inbound::Observation(value) => o.kind == ReplyKind::Observation(value.field()),
            Inbound::ScopeFrame(_) | Inbound::FilterScopeFrame(_) | Inbound::Unrecognised(_) => {
                false
            }
        };
        let at = self.outstanding.iter().position(fits)?;
        self.outstanding.remove(at).map(|o| o.seq)
    }

    // [@ANCHOR: radioctl_core_actor_drain_stale]
    /// Before a normal command is written: while an abandoned command's reply may still come,
    /// read and absorb input so that it is matched to its own request and not taken for the new
    /// command's answer. Waits at most until the last such expectation lapses, or `deadline`.
    /// Emergency commands do not call this; they go out at once and rely on the order rule in
    /// `absorb`. Returns `Some(Wait::Preempted)` or `Some(Wait::LinkDown)` when that cut it short.
    async fn drain_stale(&mut self, deadline: Instant, may_preempt: bool) -> Option<Wait> {
        let shared = Arc::clone(&self.shared);
        loop {
            self.prune_outstanding(Instant::now());
            let last = self.outstanding.iter().map(|o| o.expires).max()?;
            let until = last.min(deadline);
            if until <= Instant::now() {
                return None;
            }
            self.shared
                .counters
                .stale_drains
                .fetch_add(1, Ordering::Relaxed);
            let woken = shared.emergency_wake.notified();
            tokio::select! {
                biased;
                _ = woken, if may_preempt => {
                    if shared.emergency_pending.load(Ordering::Acquire) > 0 {
                        return Some(Wait::Preempted);
                    }
                }
                read = timeout_at(until, self.transport.read(&mut self.buffer)) => match read {
                    Err(_) => return None,
                    Ok(Err(error)) => return Some(Wait::LinkDown(error.to_string())),
                    Ok(Ok(0)) => return Some(Wait::LinkDown("end of stream".to_string())),
                    Ok(Ok(n)) => {
                        let data = self.buffer.get(..n).unwrap_or(&[]).to_vec();
                        self.log("RX", &data);
                        self.ingest(&data);
                    }
                },
            }
        }
    }

    // [@ANCHOR: radioctl_core_actor_absorb]
    /// Feeds received bytes to the engine; returns the command's result once it is decided.
    /// A reply is the command's answer only when it fits the command and the oldest outstanding
    /// request it fits is this command's (`seq`): the rig answers in order, so a fitting reply
    /// that an abandoned earlier command is still owed belongs to that command. Such a stale
    /// reply is counted, an observation among them still reaches the cache (it is a real, older
    /// reading), and the actor keeps waiting for its own answer.
    fn absorb(
        &mut self,
        data: &[u8],
        expect: ReplyKind,
        seq: u64,
        source: Source,
    ) -> Option<Reply> {
        let mut done: Option<Reply> = None;
        for item in self.engine.feed(data, self.now()) {
            let owner = self.claim_reply(&item);
            // The answer to a command already given up: never this command's, whatever it looks
            // like. Counted as stale when it would otherwise have passed for this command's.
            let stale = owner.is_some_and(|o| o != seq);
            if stale {
                self.shared
                    .counters
                    .late_replies
                    .fetch_add(1, Ordering::Relaxed);
                self.transcript
                    .push_back("LATE reply matched to an abandoned command".into());
                let would_fit = match &item {
                    Inbound::Ack => expect == ReplyKind::Ack,
                    Inbound::Nak => expect != ReplyKind::None,
                    Inbound::Observation(value) => expect == ReplyKind::Observation(value.field()),
                    Inbound::ScopeFrame(_)
                    | Inbound::FilterScopeFrame(_)
                    | Inbound::Unrecognised(_) => false,
                };
                if would_fit {
                    self.shared
                        .counters
                        .stale_replies
                        .fetch_add(1, Ordering::Relaxed);
                }
            }
            match item {
                Inbound::Observation(value) => {
                    let wanted =
                        done.is_none() && !stale && expect == ReplyKind::Observation(value.field());
                    self.observe(value, if wanted { source } else { Source::Transceive });
                    if wanted {
                        done = Some(Ok(Some(value)));
                    } else if owner.is_none() {
                        self.note_unsolicited();
                    }
                }
                Inbound::ScopeFrame(mut frame) => {
                    let seq = self
                        .shared
                        .counters
                        .scope_frames
                        .fetch_add(1, Ordering::Relaxed)
                        + 1;
                    frame.seq = seq;
                    let _ = self.shared.scope.send(frame);
                }
                Inbound::FilterScopeFrame(mut frame) => {
                    let seq = self
                        .shared
                        .counters
                        .filter_scope_frames
                        .fetch_add(1, Ordering::Relaxed)
                        + 1;
                    frame.seq = seq;
                    let _ = self.shared.filter_scope.send(frame);
                }
                Inbound::Ack if done.is_none() && !stale && expect == ReplyKind::Ack => {
                    done = Some(Ok(None))
                }
                Inbound::Nak if done.is_none() && !stale && expect != ReplyKind::None => {
                    done = Some(Err(
                        self.error(ErrorKind::Rejected, "the rig refused the command")
                    ));
                }
                Inbound::Unrecognised(bytes) => {
                    self.shared
                        .counters
                        .unrecognised
                        .fetch_add(1, Ordering::Relaxed);
                    self.log("??", &bytes);
                }
                Inbound::Ack | Inbound::Nak => {}
            }
        }
        done
    }

    // [@ANCHOR: radioctl_core_actor_note_unsolicited]
    /// A frame arrived that no command was waiting for. On a rig that reports on its own
    /// (`Capability::Transceive`) that is transceive traffic and polling slows to the maximum
    /// interval; on any other rig it is a late reply to a command already given up, counted as
    /// such and never allowed to pin polling for the rig's lifetime.
    fn note_unsolicited(&mut self) {
        if self.shared.capabilities.has(Capability::Transceive) {
            self.shared
                .counters
                .unsolicited
                .fetch_add(1, Ordering::Relaxed);
            self.poll.note_transceive();
        } else {
            self.shared
                .counters
                .late_replies
                .fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Handles bytes that arrive while no command waits (transceive, late replies).
    fn ingest(&mut self, data: &[u8]) {
        self.absorb(data, ReplyKind::None, 0, Source::Transceive);
    }

    // [@ANCHOR: radioctl_core_actor_apply_set]
    /// Records a successful set in the cache; polling reconciles it with the rig later.
    fn apply_set(&mut self, op: &Op, source: Source) {
        match op {
            Op::SetFrequency(vfo, hz) => self.observe(Observation::Frequency(*vfo, *hz), source),
            Op::SetMode(mode) => self.observe(Observation::Mode(*mode), source),
            Op::SetPtt(on) => self.observe(Observation::Ptt(*on), source),
            Op::SetSplit(on) => {
                // The transmit VFO moves with split, in the same step: an `FT` poll cached the
                // old transmit VFO, and left alone it would name the wrong VFO (and so the wrong
                // transmit frequency) until the next poll. Entering split first sets the
                // transmit VFO, leaving it first clears the split flag, so the derived transmit
                // frequency changes once.
                let rx = {
                    let cache = guard(&self.shared.cache);
                    TxState::from_cache(|f| cache.get(&f).map(|e| e.value)).rx_vfo()
                };
                if *on {
                    self.observe(Observation::TxVfo(rx.other()), source);
                    self.observe(Observation::Split(true), source);
                } else {
                    self.observe(Observation::Split(false), source);
                    self.observe(Observation::TxVfo(rx), source);
                }
            }
            Op::SelectReceiver(rx) => self.observe(Observation::Receiver(*rx), source),
            Op::SetTxReceiver(rx) => self.observe(Observation::TxReceiver(*rx), source),
            Op::SetDualWatch(on) => self.observe(Observation::DualWatch(*on), source),
            Op::SetRepeaterShift(shift) => self.observe(Observation::RepeaterShift(*shift), source),
            Op::SetRepeaterOffset(hz) => self.observe(Observation::RepeaterOffset(*hz), source),
            Op::SetToneMode(mode) => self.observe(Observation::ToneMode(*mode), source),
            Op::SetCtcssTone(tone) => self.observe(Observation::CtcssTone(*tone), source),
            Op::SetDcsCode(code) => self.observe(Observation::DcsCode(*code), source),
            Op::SetRit(on) => self.observe(Observation::Rit(*on), source),
            Op::SetXit(on) => self.observe(Observation::Xit(*on), source),
            Op::SetRitOffset(hz) => self.observe(Observation::RitOffset(*hz), source),
            Op::SetFilterWidth(hz) => self.observe(Observation::FilterWidth(*hz), source),
            Op::SetLevel(level, value) => self.observe(Observation::Level(*level, *value), source),
            Op::SetMemoryChannel(n) => {
                // The recall retunes the rig to what the channel holds, unreported: what the
                // cache says about frequency, mode and split is stale, and the transmit
                // frequency derived from it would name the old band. Drop it so the next read
                // (and the key-on check's priming read) asks the rig.
                {
                    let mut cache = guard(&self.shared.cache);
                    for field in [
                        Field::Frequency(Vfo::A),
                        Field::Frequency(Vfo::B),
                        Field::Mode,
                        Field::FilterWidth,
                        Field::Split,
                        Field::TxVfo,
                        Field::ActiveTxFrequency,
                    ] {
                        cache.remove(&field);
                    }
                }
                self.observe(Observation::MemoryChannel(*n), source)
            }
            Op::SetFunction(function, on) => {
                self.observe(Observation::Function(*function, *on), source)
            }
            Op::SetScopeOutput(on) => self.observe(Observation::ScopeOutput(*on), source),
            Op::SetScopeAxis(rx, axis) => self.observe(Observation::ScopeAxis(*rx, *axis), source),
            Op::SetScopeSpan(rx, span) => self.observe(Observation::ScopeSpan(*rx, *span), source),
            Op::SetScopeReference(rx, centi_db) => {
                self.observe(Observation::ScopeReference(*rx, *centi_db), source)
            }
            Op::SetScopeSetting(rx, setting, code) => {
                self.observe(Observation::ScopeSetting(*rx, *setting, *code), source)
            }
            Op::SendCw(_) => self.arm_watchdog(Instant::now()),
            // A stop clears the CW buffer but says nothing about PTT: the rig may still be keyed
            // by hand or by a `SetPtt(true)`, so the watchdog stays armed until a poll or a
            // transceive report shows the rig receiving.
            Op::StopCw => {}
            _ => {}
        }
    }

    // [@ANCHOR: radioctl_core_actor_arm_watchdog]
    /// Starts the transmit watchdog if it is not running.
    fn arm_watchdog(&mut self, now: Instant) {
        if self.keyed_since.is_none() {
            self.keyed_since = Some(now);
            self.transcript.push_back("WATCHDOG armed".to_string());
        }
    }

    // [@ANCHOR: radioctl_core_actor_observe]
    fn observe(&mut self, value: Observation, source: Source) {
        let field = value.field();
        let now = Instant::now();
        match value {
            Observation::Ptt(true) => self.arm_watchdog(now),
            Observation::Ptt(false) => self.keyed_since = None,
            _ => {}
        }
        let mut changes = Vec::new();
        {
            let mut cache = guard(&self.shared.cache);
            let old = cache.get(&field).map(|e| e.value);
            cache.insert(field, CacheEntry { value, at: now });
            if old != Some(value) {
                changes.push(Change {
                    field,
                    old,
                    new: value,
                });
            }
            // The transmit frequency is derived here, so every engine gets it and the callback
            // fires when it changes, whichever field moved it.
            let state = TxState::from_cache(|f| cache.get(&f).map(|e| e.value));
            if let Some(hz) = state.active_tx_frequency() {
                let derived = Observation::ActiveTxFrequency(hz);
                let before = cache.get(&Field::ActiveTxFrequency).map(|e| e.value);
                if before != Some(derived) {
                    cache.insert(
                        Field::ActiveTxFrequency,
                        CacheEntry {
                            value: derived,
                            at: now,
                        },
                    );
                    changes.push(Change {
                        field: Field::ActiveTxFrequency,
                        old: before,
                        new: derived,
                    });
                }
            }
        }
        if changes.is_empty() {
            return;
        }
        self.emit(RigEvent {
            rig: self.shared.id.clone(),
            source,
            changes,
        });
    }

    // [@ANCHOR: radioctl_core_actor_emit]
    /// Sends an event to the stream subscribers. A broadcast send never waits for a subscriber.
    fn emit(&self, event: RigEvent) {
        self.shared.counters.events.fetch_add(1, Ordering::Relaxed);
        let _ = self.shared.events.send(event.clone());
    }

    // [@ANCHOR: radioctl_core_actor_poll_reserved]
    /// The transmit state's reserved share: before a queued command is served, read the PTT
    /// state if that has not been done for `PollConfig::ptt_reserve`. Without it a client issuing
    /// back-to-back commands keeps polling from ever running, and a radio that unkeyed (or keyed)
    /// on its own is never noticed, so the watchdog and the cache stay wrong for as long as the
    /// traffic lasts.
    async fn poll_reserved(&mut self) {
        if !self.shared.link_up.load(Ordering::Acquire) {
            return;
        }
        let Some(entry) = self
            .poll
            .take_starved(Field::Ptt, Instant::now(), self.ptt_reserve)
        else {
            return;
        };
        self.shared
            .counters
            .reserved_polls
            .fetch_add(1, Ordering::Relaxed);
        self.poll_entry(entry).await;
    }

    // [@ANCHOR: radioctl_core_actor_poll_once]
    async fn poll_once(&mut self) {
        let now = Instant::now();
        let transmitting = matches!(
            guard(&self.shared.cache).get(&Field::Ptt).map(|e| e.value),
            Some(Observation::Ptt(true))
        );
        let mut entry = None;
        while self.poll.next_due().is_some_and(|due| due <= now) {
            entry = self.poll.take_due(now, transmitting);
            if entry.is_some() {
                break;
            }
        }
        let Some(entry) = entry else {
            return;
        };
        self.poll_entry(entry).await;
    }

    // [@ANCHOR: radioctl_core_actor_poll_entry]
    /// Reads one polled field and adapts its interval from whether it changed.
    async fn poll_entry(&mut self, entry: PollEntry) {
        let now = Instant::now();
        let before = guard(&self.shared.cache).get(&entry.field).map(|e| e.value);
        let timeout = self.engine.description().timing.timeout;
        self.shared.counters.polls.fetch_add(1, Ordering::Relaxed);
        let result = self
            .run_command(
                &entry.op,
                deadline_after(now, timeout),
                Source::Poll,
                true,
                None,
            )
            .await;
        let after = guard(&self.shared.cache).get(&entry.field).map(|e| e.value);
        self.poll.report(
            entry.field,
            before != after,
            result.is_err(),
            Instant::now(),
        );
    }
}

// [@ANCHOR: radioctl_core_deadline_after]
/// `from + wait`, saturating: a duration too large for the clock (`Duration::MAX`, an absurd
/// timing value from a rig file) gives the farthest representable instant instead of a panic
/// that would kill the actor or the caller's task.
fn deadline_after(from: Instant, wait: Duration) -> Instant {
    from.checked_add(wait).unwrap_or_else(|| {
        let mut wait = wait;
        loop {
            wait /= 2;
            if let Some(at) = from.checked_add(wait) {
                return at;
            }
        }
    })
}

// [@ANCHOR: radioctl_core_link_changed]
/// Waits for the next link status change; `false` when the watch's sender is gone. Pending
/// forever without a watch (the branch that calls it is disabled then).
async fn link_changed(watch: Option<&mut watch::Receiver<LinkStatus>>) -> bool {
    match watch {
        Some(watch) => watch.changed().await.is_ok(),
        None => std::future::pending::<bool>().await,
    }
}

// [@ANCHOR: radioctl_core_wait_until]
async fn wait_until(due: Option<Instant>) {
    match due {
        Some(at) => sleep_until(at).await,
        None => std::future::pending::<()>().await,
    }
}
