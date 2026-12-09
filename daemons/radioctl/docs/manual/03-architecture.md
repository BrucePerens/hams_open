# 3. Architecture

## Layers

```text
  outside programs        WSJT-X, fldigi, loggers          your Rust application
        |                       |           |                       |
   pty / TCP (CI-V, CAT)   rigctld text protocol            RigHandle (direct)
        |                       |                                   |
 radioctl-splitter          radioctld                               |
        \_______________________|___________________________________/
                                |
                       RigHandle  (Clone + Send + Sync; channels only)
                                |
                  rig actor  (one per radio, one command at a time)
                    |  queue + priorities + deadlines + cache + polling + events
                    |
              ProtocolEngine  (sans-IO: bytes in, bytes and events out)
                    |
              Transport  (any tokio AsyncRead + AsyncWrite)
                    |
        serial / USB-serial / TCP / in-memory virtual rig
```

The proposal lists six layers: transport, protocol engine, rig profile, capability model, public API,
and services. In the code they are:

| Proposal layer | In the code |
|---|---|
| Transport | `radioctl_core::transport::Transport`, `serial`, `usb`, `tcp`, `keyer` (chapter [5](05-transports.md)) |
| Protocol engine | `radioctl_core::engine::ProtocolEngine`; engines in `radioctl-protocols` (chapter [7](07-protocol-engines.md)) |
| Rig profile | `RigDescription` and the TOML files in `rigs/` (chapter [6](06-rig-descriptions.md)) |
| Capability model | `Capability` and `CapabilitySet` |
| Public API | `RigHandle` (chapter [4](04-api.md)) |
| Services | `radioctl-splitter`, `radioctld` (chapters [8](08-protocol-splitter.md), [9](09-radioctld.md)) |

The proposal calls the public API "typed capability traits". The code does not have traits per
capability. It has one closed command enum, `Op`, a `Capability` enum, and a `CapabilitySet` that
`RigHandle::submit` checks every command against: a command whose capability is not in the rig's
description is refused with `Unsupported` before it is queued. A few typed convenience methods
(frequency, mode, PTT, signal) exist on the handle; everything else goes through `execute(Op)`.

## The rig actor

`rig::spawn` builds one actor per radio. The actor owns the transport and the engine, so a rig is
single-threaded internally while any number of tasks and threads hold clones of its handle.

Its loop (`Actor::run`) waits on four sources in a fixed priority order:

1. the **emergency channel**: unkeying the transmitter (`Op::SetPtt(false)`), capacity 16 (a full channel
   coalesces unkeys instead of refusing them);
2. the **command queue**: ordinary commands in arrival order, capacity `queue_capacity` (default 64);
3. the **transport**: bytes the radio sent on its own (transceive frames, late replies);
4. the **poll timer**: the next due read, only when nothing above is ready.

Each command carries a deadline (the call's timeout, by default 2 seconds) and gets exactly one
answer: a value, or a typed `RigError`. The actor never hangs a caller. Behaviour worth knowing:

- **Spacing and retries.** The description's `inter_command_ms` is kept between writes. A command
  that times out is repeated up to `retries` more times, except a command that transmits, which is
  never repeated. (`SetPtt(false)` does not transmit, so it is repeated.)
- **Preemption.** Unkeying jumps the queue and abandons a command that is waiting for a reply (that
  command ends with `Cancelled`). It never interrupts a write in progress. The abandoned command's
  late answer, if it arrives, is matched to the abandoned command by order (the radio answers in the
  order it was asked) and never taken for a later command's reply; an observation among them still
  reaches the cache as an older reading (chapter [10](10-safety.md), "Late replies").
- **Fail closed on the unknown.** If a command that transmits (`SetPtt(true)`, `SendCw`) was written to
  the radio and never answered, or its write timed out part way, the actor sends an unkey itself before
  it reports the timeout, because the radio may be keyed. That unkey is not preemptible, waits at most
  the engine's reply timeout, and leaves `FAIL CLOSED unkey: <why>` in the transcript. When the last
  `RigHandle` is dropped and the actor stops, it does the same for a radio whose cache says keyed or whose
  transmit gate was open. An unkey is tried up to three times with a short backoff; one that cannot be done
  (every attempt unanswered or refused, the link down, no command for it) is counted
  (`RigStats::unkey_failures`) and reported as an `Alarm::UnkeyFailed` event, never dropped silently.
- **Transmit watchdog.** From the moment the radio is keyed (by command, or seen keyed by polling or
  transceive) or Morse is sent, the actor runs a dead-man timer of its own, independent of the caller.
  Past `RigOptions::max_transmit` (default 180 s; `Duration::MAX` disables it, which the owner must decide)
  or past a lapse of the caller's heartbeat (`RigOptions::heartbeat`, off by default, kept alive with
  `RigHandle::heartbeat()`, enforced only while transmitting) it unkeys through the fail-closed path,
  preempting a command that is waiting for a reply, and emits an alarm event (`TransmitTimeout` or
  `HeartbeatLapsed`, `Source::Watchdog`). A radio still seen keyed afterwards re-arms it.
- **An unkey is never refused for want of a queue slot.** When the emergency queue is full the request rides
  on the unkey already queued and receives its result (`RigStats::unkeys_coalesced`).
- **Saturating deadlines.** A timeout too large for the clock (`Duration::MAX`) becomes the farthest
  representable instant instead of a panic.
- **Derived transmit frequency.** After every observation the actor recomputes `active_tx_frequency` from
  the cached split, VFO and frequency values and adds it to the event when it changed (chapter
  [4](04-api.md)).
- **Cache.** A successful set updates the cache at once, including Kenwood-style sets that have no
  reply; polling reconciles it with the radio later.
- **Link loss.** If the transport read or write fails or ends, the actor marks the link down and
  every later command fails with `LinkDown`. This is final for that actor: there is no reconnect
  inside it. Serial reconnection happens below the actor, in the transport (chapter [5](05-transports.md)),
  and the actor does not see it.

## The runtime model

The application owns the tokio runtime. This is design decision 1 and the proposal's section 13.

- Constructors take a `tokio::runtime::Handle` (`rig::spawn`) or use the current one
  (`rig::spawn_current`) and spawn the actor on it. The runtime needs the time driver.
- The library never builds a runtime of its own by default and contains no `block_on`.
- One exception exists behind the cargo feature `owned-runtime` (off by default):
  `rig::spawn_with_owned_runtime` builds a one-worker runtime and returns an `OwnedRig`, for a
  program that is not a tokio program. It was meant for the C ABI, but `radioctl-capi` builds its own runtime so that a C caller can block on it from any thread. `radioctld` does not use it:
  the `radioctld` binary builds one multi-thread runtime for all rigs and passes its `Handle` in. The
  binary calls `block_on` on it; that is the application's right, not the library's.
- A `RigHandle` only awaits `mpsc` and `oneshot` channels, which work across runtimes. So a handle
  can be used from a different runtime than the actor's, or from a thread with no runtime (the
  tests do both; see the end of this chapter).
- Blocking work runs on dedicated threads, never on runtime workers: serial port I/O, pseudo-terminal
  I/O.

## Sans-IO engines

A protocol engine is a pure state machine. It is given an `Op` and returns the bytes to write and
what reply to expect; it is given received bytes and the current time as a `Duration` and returns
decoded events. The trait, from `radioctl-core/src/engine.rs`:

```rust signatures
pub trait ProtocolEngine: Send + 'static {
    fn description(&self) -> &RigDescription;

    fn encode(&mut self, op: &Op) -> Result<Request, RigError>;

    fn feed(&mut self, bytes: &[u8], now: Duration) -> Vec<Inbound>;

    fn link_restored(&mut self) -> Vec<Request> {
        Vec::new()
    }

    fn open_requests(&mut self) -> Vec<Request> {
        Vec::new()
    }

    fn set_line_baud(&mut self, baud: u32) {
        let _ = baud;
    }
}

pub struct Request {
    pub bytes: Vec<u8>,
    pub reply: ReplyKind,
}

pub enum ReplyKind {
    None,
    Ack,
    Observation(Field),
}
```

`open_requests` and `link_restored` are the engine's session set-up: the actor writes the first
once when it starts with the link up, the second after a link loss, before it serves any command.
The Icom PCR engine uses both to send `H101` (power on) and `G300` (no automatic updates), as
Hamlib does when it opens the rig.

`set_line_baud` tells the engine the line speed once, before its first command; only the CI-V engine uses
it, to size the `FE` wake run of the CAT power-on command (chapter [7](07-protocol-engines.md)).

`encode_lines` is the third hook, for a radio that has no byte stream. A receiver such as the
SAT-Schneider DRT1 is tuned by clocking a DDS chip through the serial RTS and DTR lines and break. For
such an op the engine returns a list of steps (`LineStep`: the line, whether it is asserted, and how
long to hold before the next step) instead of bytes. The actor drives them through
`RigOptions::control_lines` (a `ControlLines` implementation, whose `set_control` a serial link provides)
and the command is complete with the last step. Break is a `ControlLine` of its own and never a `KeyLine`,
so the keyer cannot key on it; the actor refuses an op that transmits, a missing line handle and a
passed deadline, and the gate is not the engine's business (design decision 25).

`Inbound` is what an engine decodes from received bytes: an `Observation` (a value, asked for or not),
`Ack` or `Nak` (the radio accepted or refused the last command), `Unrecognised(bytes)` (bytes that formed no
known frame), or a `ScopeFrame` (one complete spectrum sweep, which the actor publishes on the scope stream
rather than in the cache). The enum grows with the engines, so it is described here and not copied.

Because an engine touches no socket, port, runtime or clock, it can be replayed from a transcript,
driven by property tests with arbitrary bytes, and run against a virtual rig in a plain unit test. The
price is a little glue per transport, which `radioctl-core` provides once.

## The event stream

Status changes reach the application through a `tokio::sync::broadcast` channel
(`RigHandle::events`). The actor does one non-blocking `send` per event and never waits for a
subscriber. Each subscriber is a stream the application drives from its own task on its own runtime;
the library starts no thread for it. A subscriber that lags skips the oldest events and the skip is
counted (`stream_lagged`, and `EventStream::lagged()` per subscriber). A subscriber that panics or
stalls affects only itself. Chapter [4](04-api.md) shows it. (Earlier versions ran a synchronous
callback on a dedicated thread; design decision 20 records why that was removed.)

## Threading and cancellation

| Thing | Runs on | Stops when |
|---|---|---|
| Rig actor | the caller's runtime | every `RigHandle` clone is dropped (after its fail-closed unkey) |
| Serial supervisor and reader | OS threads, one supervisor per port and one reader per connection | the byte stream handed to the actor is dropped |
| Pty reader and writer (splitter) | two OS threads per endpoint | the `PtyEndpoint` is dropped |
| Splitter clients, `radioctld` listeners and clients | tasks on the caller's runtime | the client disconnects, or the server is shut down |

Cancellation rules, from the code:

- Dropping the future returned by `execute` or a typed read does **not** cancel the command. It has
  already been queued when the future was first polled; the actor still runs it and discards the
  reply. A caller that needs to stop a transmission uses `set_ptt(false)`, not a drop.
- Every command has a deadline enforced inside the actor, not by the caller's future. A command whose
  deadline has passed before it runs ends with `Timeout`.
- The emergency unkey is the only preemption.
- Shutting a rig down means dropping its handles; the actor then unkeys a radio that may be keyed, as
  above. For `radioctld`, `Daemon::stop` closes the listeners and clients and always sends each rig an
  unkey.

## What the tests prove about this chapter

`crates/radioctl-core/tests/integration/actor.rs` contains, among others: a slow rig does not delay another rig's
PTT-off; PTT-off abandons a slow read on the same rig; a stalled stream subscriber never delays PTT-off; a panicking subscriber task leaves the rig and other
subscribers alone; a lagging stream subscriber skips and counts; the stream ends when the rig stops; two rigs on two runtimes work and a handle works with no runtime at all; the owned-runtime
constructor works without any caller runtime; the description's inter-command gap is kept.
