# radioctl transmit actor (`crates/radioctl-core/src/tx_actor.rs`)

One owner task per radio for the key state machine, over a `RigHandle`. The mechanism is here; the policy (revocation, band and licence, ownership, power cap, protection) and the antenna-switch owner are supplied through two traits. Design: `docs/proposals/RELAY_RADIO_ACTOR_AND_ANTENNA_LEASES.md` in hams_com, sections 4.1 to 4.3 and migration step 7. Tests: `crates/radioctl-core/tests/integration/tx_actor.rs`.

### `KeyState` [@ANCHOR: radioctl:radioctl_core_tx_actor_key_state]

**Purpose and location.** Where the key state machine is. Defined in `crates/radioctl-core/src/tx_actor.rs` as a pub `enum` deriving Debug, Clone, Copy, PartialEq, Eq.

| Variant | Meaning |
|---|---|
| `Idle` | Not keyed, nothing asked. |
| `Arming` | A key request is being checked against the policy, leased and written. |
| `Keyed` | PTT-on was written and the lease is held. |
| `Cw` | Morse text is being sent through the rig's keyer and the lease is held; PTT-on was not written. |
| `Unkeying` | A PTT-off is being sent until the rig confirms it. |

**Invariants, ownership and concurrency.** Plain data, copied by value. Only the actor changes it, through a `tokio::sync::watch` channel. `Keyed` is entered only after the policy check, the lease and the PTT-on write all succeeded; the lease is given back only after the PTT-off is confirmed.

**Serialized form.** None.

**Functions that touch it.** `TxHandle::state`, `TxHandle::watch`.

**See also:** test `key_takes_the_lease_then_keys_and_unkey_releases_it_after_the_off (tests/integration/tx_actor.rs)`.

### `TxPolicy` [@ANCHOR: radioctl:radioctl_core_tx_actor_policy]

**Purpose and location.** What the caller enforces about transmitting. A pub trait in `crates/radioctl-core/src/tx_actor.rs` with an `Owner` type (who the request is for, `()` when unused) and two async methods that answer `Err(reason)` to refuse: `check(&RigHandle, owner)` before a key-on is written, and `recheck(&RigHandle, owner)` about once a second while keyed (a refusal makes the actor unkey). Two hooks default to nothing: `keyed(owner)` runs once PTT-on is written, before the key request is answered, and `ended(owner)` once the PTT-off is confirmed (also for an arming that was abandoned), both before the lease goes back; neither runs for Morse.

**Invariants, ownership and concurrency.** `Send + Sync + 'static`; the actor owns its policy and calls it from its one task, so a call never overlaps another call of the same actor. The time limit stays on the rig's watchdog, not here.

**Serialized form.** None.

**Functions that touch it.** `spawn`.

**See also:** test `a_policy_refusal_writes_nothing_and_takes_no_lease (tests/integration/tx_actor.rs)`.

`keying` runs after the lease is granted and before the PTT-on is written, so a watchdog can be armed ahead of the carrier; an `Err` refuses the key-on, and `ended` follows any failed or abandoned key-on.

### `LeaseClient` [@ANCHOR: radioctl:radioctl_core_tx_actor_lease_client]

**Purpose and location.** The owner of the antenna path (an external switch's owner task). A pub trait in `crates/radioctl-core/src/tx_actor.rs`: `acquire(nonce)` is asked before PTT-on and `Err(reason)` refuses the key-on; `release(nonce)` returns the path after the PTT-off is confirmed.

**Invariants, ownership and concurrency.** `nonce` is new for each arming attempt, so a late reply to an old attempt can be told apart. `release` is also called for an attempt that was abandoned or refused, when the lease may or may not have been granted, so an implementation must accept a nonce that holds nothing. Every acquire is followed by a release for the same nonce.

**Serialized form.** None.

**Functions that touch it.** `spawn`.

**See also:** test `a_denied_lease_refuses_the_key_on_and_is_given_back (tests/integration/tx_actor.rs)`.

### `NoLease` [@ANCHOR: radioctl:radioctl_core_tx_actor_no_lease]

**Purpose and location.** A `LeaseClient` for a radio with no external switch: the lease is always granted and nothing is held. A pub unit struct in `crates/radioctl-core/src/tx_actor.rs` deriving Debug, Clone, Copy, Default.

**Invariants, ownership and concurrency.** No state, no locks.

**Serialized form.** None.

**Functions that touch it.** `spawn` (as the `lease` argument).

**See also:** test `an_unkey_in_idle_still_sends_the_off_and_no_lease_is_needed (tests/integration/tx_actor.rs)`.

### `TxHandle` [@ANCHOR: radioctl:radioctl_core_tx_actor_handle]

**Purpose and location.** A handle to a radio's transmit actor. A pub struct in `crates/radioctl-core/src/tx_actor.rs` holding a `RigHandle`, the actor's mailbox and a state receiver. Clone it freely; every clone talks to the same actor.

**Invariants, ownership and concurrency.** When the last clone is dropped the actor unkeys (if it was keyed), gives the lease back and ends. The mailbox is unbounded so an unkey never waits for space.

**Serialized form.** None.

**Functions that touch it.** `spawn`, `key`, `unkey`, `state`, `watch`.

**See also:** test `dropping_every_handle_while_keyed_unkeys (tests/integration/tx_actor.rs)`.

### `pub fn spawn<P: TxPolicy, L: LeaseClient>(rig: RigHandle, policy: P, lease: L, recheck: Duration) -> TxHandle` [@ANCHOR: radioctl:radioctl_core_tx_actor_spawn]

Starts the transmit actor for `rig` on the current tokio runtime (it must be called inside one). `recheck` is how often the policy is asked again while keyed (about a second in production). Returns the handle. The actor starts Idle and sends nothing to the rig until asked.

### `pub async fn key(&self) -> Result<(), RigError>` [@ANCHOR: radioctl:radioctl_core_tx_actor_key]

Keys the transmitter: asks the policy, takes the antenna lease, then writes PTT-on with `RigHandle::set_ptt_on_if` using the off counter read when `key` was called (before the request waits for anything). `Ok(())` once the rig is keyed, or at once when it already is (no second lease). A policy or lease refusal is `Rejected` with the reason. An unkey that came while the request was arming is `Superseded`. In every error case PTT-on was never written (or the PTT-off was sent after it) and the lease was given back. A request that arrives while another is arming joins it and gets the same answer. `LinkDown` when the actor has stopped.

### `pub async fn send_cw(&self, text: &str) -> Result<(), RigError>` [@ANCHOR: radioctl:radioctl_core_tx_actor_send_cw]

Sends Morse text through the rig's keyer under the same rules as a key-on. The off counter is read in the handle before anything waits; the actor asks the policy, takes the antenna lease, then writes the text with `RigHandle::send_cw_if` (a rig that had an unkey since refuses it, `Superseded`, nothing written). `Ok(())` once the rig has the text buffered; the state is then `Cw` and the actor holds the lease for `RigHandle::cw_hold` of the text, because no PTT read shows keyer Morse. A second text sent meanwhile goes through the same checks and extends the hold. When the text is over (and PTT-on was never written) the actor gives the lease back; it sends no PTT-off of its own, which would count as an off request and cancel a key request that waited behind the Morse. An unkey stops the Morse (`StopCw`) with the PTT-off; an unkey while the request is arming means nothing is sent. A key request made during Morse waits until the Morse has ended.

### `pub async fn key_as(&self, owner: O) -> Result<(), RigError>` [@ANCHOR: radioctl:radioctl_core_tx_actor_key_as]

`key` for a request made on behalf of `owner`: the owner travels in the key message to the policy's `check`, is kept for the hold so `recheck` and the `keyed`/`ended` hooks see it, and is dropped when the hold ends. A key request that joins one already arming gets the arming one's owner. `key` is `key_as(O::default())`.

### `pub async fn send_cw_as(&self, owner: O, text: &str) -> Result<(), RigError>` [@ANCHOR: radioctl:radioctl_core_tx_actor_send_cw_as]

`send_cw` for `owner`, who reaches the policy's `check` (a text sent while a hold is in progress is checked for its own owner). `send_cw` is `send_cw_as(O::default(), text)`.

### `pub async fn unkey(&self) -> Result<(), RigError>` [@ANCHOR: radioctl:radioctl_core_tx_actor_unkey]

Unkeys, safe in any state. It first submits PTT-off to the rig itself, which counts as an off request at once, so a key-on that is still waiting on the policy or the lease is refused by the rig even before the actor reads its mailbox; it also tells the actor so it leaves Arming or Keyed and gives the lease back after the off is confirmed. Returns the rig's answer to the PTT-off. An unkey that finds the actor Idle still sends the off.

### `pub fn state(&self) -> KeyState` [@ANCHOR: radioctl:radioctl_core_tx_actor_state]

The actor's current state. A plain read of the watch channel; no rig traffic.

### `pub fn watch(&self) -> watch::Receiver<KeyState>` [@ANCHOR: radioctl:radioctl_core_tx_actor_watch]

A receiver that changes whenever the state does, for a caller that wants to wait for Idle or Keyed.

### `async fn arm<P: TxPolicy, L: LeaseClient>(rig: &RigHandle, policy: &P, lease: &L, nonce: u64, epoch: u64) -> Result<(), RigError>` [@ANCHOR: radioctl:radioctl_core_tx_actor_arm]

The arming sequence, in this order: the policy's `check`, the lease's `acquire(nonce)`, then PTT-on with `set_ptt_on_if(epoch)`. A policy or lease refusal is `Rejected` with the reason; the rig's `Superseded` passes through. It stops at the first refusal, so a refused check asks for no lease. The actor drops it when an unkey arrives, which abandons the sequence between any two awaits.

### `async fn run(mut self)` [@ANCHOR: radioctl:radioctl_core_tx_actor_run]

The actor's task. Idle: waits for a message; an Unkey sends PTT-off and answers with the rig's result, a Key goes to `key`. When every handle is gone it unkeys if the state is Keyed (and gives the lease back) and ends.

### `async fn key(&mut self, waiting: Vec<Reply>)` [@ANCHOR: radioctl:radioctl_core_tx_actor_key_request]

One key request, and any that join it while Arming, from Arming through Keyed and Unkeying back to Idle. Takes a new nonce and reads the off counter before any wait. While `arm` runs it also reads the mailbox: another Key joins the waiting set, an Unkey (or every handle gone) abandons the attempt, sends PTT-off until confirmed, gives the lease back, and answers the waiting keys `Superseded`. A refused or failed attempt gives the lease back and answers the waiting keys with the error. A successful one answers them `Ok` and runs `keyed`.

### `async fn keyed(&mut self)` [@ANCHOR: radioctl:radioctl_core_tx_actor_keyed]

The Keyed state. A Key message is answered `Ok` at once; an Unkey message, every handle gone, or a policy `recheck` that refuses (asked every `recheck` interval) ends it: PTT-off until confirmed, lease given back, state Idle, and the Unkey callers answered with the rig's result. The recheck's reason is not reported: the unkey is the effect.

### `async fn unkeying(&mut self, waiters)` [@ANCHOR: radioctl:radioctl_core_tx_actor_unkeying_result]

Ends the Morse, then `begin_off`. The lease is returned only after a read-back shows the radio unkeyed.

### `type Reply` [@ANCHOR: radioctl:radioctl_core_tx_actor_reply]

The one-shot channel a request is answered on: `Result<(), RigError>`. A dropped sender reads as `LinkDown` in the handle.

### `enum Msg` [@ANCHOR: radioctl:radioctl_core_tx_actor_msg]

The actor's mailbox messages, private. `Key { epoch, reply }`, `Unkey { reply }` and `Cw { text, epoch, reply }`; `epoch` is the off counter the handle read when the request was submitted.

### `enum Kind` [@ANCHOR: radioctl:radioctl_core_tx_actor_kind]

What an arming attempt ends in, private. `Ptt` writes PTT-on; `Cw(text)` writes the Morse text to the rig's keyer. Both go through the same policy check, lease and off check.

### `struct Actor<P, L>` [@ANCHOR: radioctl:radioctl_core_tx_actor_actor]

The task's own data, private. `rig`, `policy`, `lease` (shared so a lease call never borrows the actor), `recheck` (period), `rx` (mailbox), `state` (the watch sender), `nonce` (new for each arming attempt), `cw_until` (when the Morse in progress ends, None when none), `ptt` (PTT-on was written for the current hold), `later` (requests that arrived while another was arming, served in order once Idle). Only the actor's task touches it.

### `async fn more_cw(&mut self, text, epoch)` [@ANCHOR: radioctl:radioctl_core_tx_actor_more_cw]

More Morse while a hold is in progress, private. Runs the policy check and `send_cw_if` with the epoch the caller read at submit (no second lease: the hold's lease covers it), then moves the hold's end out by `RigHandle::cw_hold` of the text, counted from the end of the text already queued. A refusal leaves the hold as it was. Test: `more_morse_extends_the_hold_and_a_key_waits_for_the_text_to_end (tests/integration/tx_actor.rs)`.
### `pub struct Timing` [@ANCHOR: radioctl:radioctl_core_tx_actor_timing]

The clocks of a hold (Keyed or Cw). Fields: `recheck` (how often the policy is asked again), `heartbeat` (None, or how often the actor reads the radio's PTT while a lease is held), `heartbeat_misses` (how many unanswered beats in a row give the radio up as dead, default 3), `lease_max` (None, or the longest a lease may be held: the mode's time limit plus a margin). `Timing::new(recheck)` has no heartbeat and no lease limit. A beat that is answered with "not keyed" while the actor believes PTT is on means an off-only layer (the watchdog) unkeyed the radio: the hold ends. A rig that answers a beat `Unsupported` counts as alive. Ending a hold this way is an unkey: the PTT-off is repeated until the rig confirms it and the lease is given back only then (a dead radio keeps its lease, so the antenna switch does not move under a carrier that may still be up). Tests: `a_silent_radio_is_given_up_in_seconds_and_the_lease_stays_until_the_off_is_confirmed`, `the_lease_limit_unkeys_a_carrier_that_outlived_it` (tests/integration/tx_actor.rs).

### `pub fn spawn_with(rig, policy, lease, timing) -> TxHandle` [@ANCHOR: radioctl:radioctl_core_tx_actor_spawn_with]

`spawn` with every clock of `Timing`; `spawn(.., recheck)` is `spawn_with(.., Timing::new(recheck))`.

### `async fn wait_for(at: Option<Instant>)` [@ANCHOR: radioctl:radioctl_core_tx_actor_wait_for]

Sleeps until `at`; never returns when there is none, so a `select!` arm for an unset clock is inert.

### `pub async fn retune(&self, while_keyed: bool) -> Result<RetunePermit<O>, RigError>` [@ANCHOR: radioctl:radioctl_core_tx_actor_retune]

Holds the radio for a frequency, mode or split change, so a key-on is never checked against one frequency and written on another.

### `pub struct RetunePermit` [@ANCHOR: radioctl:radioctl_core_tx_actor_retune_permit]

Dropping it ends the retune.

### `fn answer_retune` [@ANCHOR: radioctl:radioctl_core_tx_actor_answer_retune]

Grants or refuses a retune; a caller that gave up ends its own retune.

### `send_cw_queued` [@ANCHOR: radioctl:radioctl_core_tx_actor_send_cw_queued]

Sends a long Morse message piece by piece, checked before each, and returns when it has been keyed out.

### `stop_cw` [@ANCHOR: radioctl:radioctl_core_tx_actor_stop_cw]

Stops the Morse, queued or being sent; a PTT carrier stays up.

### `job` [@ANCHOR: radioctl:radioctl_core_tx_actor_job]

A queued message: the pieces still to write and who waits.

### `next_job` [@ANCHOR: radioctl:radioctl_core_tx_actor_next_job]

The next queued message still waited for, unless a retune holds the radio.

### `start_job` [@ANCHOR: radioctl:radioctl_core_tx_actor_start_job]

Arms an idle radio with a message's first piece.

### `ride` [@ANCHOR: radioctl:radioctl_core_tx_actor_ride]

Writes a queued message under a PTT hold without ending it.

### `cw_hold` [@ANCHOR: radioctl:radioctl_core_tx_actor_cw_hold]

**Purpose.** How long the actor times a piece of Morse: the policy's `TxPolicy::cw_time` when the caller knows the speed, else `RigHandle::cw_hold`, which assumes the slowest speed it has been told of (5 words per minute by default) plus its hang. **Why.** A caller that sends a long message piece by piece at a speed it set would otherwise leave long silences between the pieces.

### `piece` [@ANCHOR: radioctl:radioctl_core_tx_actor_piece]

Checks, writes and times one piece.

### `finish_job` [@ANCHOR: radioctl:radioctl_core_tx_actor_finish_job]

Ends the message: stops the keyer on failure, tells the policy, answers the caller.

### `end_queued` [@ANCHOR: radioctl:radioctl_core_tx_actor_end_queued]

An unkey or stop ends every waiting message.

### `RetunePermit::drop` [@ANCHOR: radioctl:radioctl_core_tx_actor_retune_permit_drop]

Tells the actor the retune is over.

### `key_hold_as` [@ANCHOR: radioctl:radioctl_core_tx_actor_key_hold_as]

Keys and answers with the number of the PTT hold.

### `hold` [@ANCHOR: radioctl:radioctl_core_tx_actor_hold]

The number of the PTT hold that is up.

### `unkey_hold` [@ANCHOR: radioctl:radioctl_core_tx_actor_unkey_hold]

Unkeys only if the named hold is still up, decided by the actor.

### `new_hold` [@ANCHOR: radioctl:radioctl_core_tx_actor_new_hold]

Numbers a new hold.

### `rekey` [@ANCHOR: radioctl:radioctl_core_tx_actor_rekey]

A key request while keyed writes PTT-on again and moves the hold to its owner.

### `emergency_cw_stops` [@ANCHOR: radioctl:radioctl_core_tx_actor_emergency_cw_stops]

Counts the process-wide stops.

### `stop_all_cw` [@ANCHOR: radioctl:radioctl_core_tx_actor_stop_all_cw]

Stops the Morse of every actor in the process without a handle; never waits, never keys.

### `emergency_stopped` [@ANCHOR: radioctl:radioctl_core_tx_actor_emergency_stopped]

True once after each process-wide stop.

### `stop_morse` [@ANCHOR: radioctl:radioctl_core_tx_actor_stop_morse]

Ends the Morse of a hold, queued or being sent.

### `release_after_morse` [@ANCHOR: radioctl:radioctl_core_tx_actor_release_after_morse]

Ends a Morse-only hold and asks the rig whether it receives, which disarms the rig's transmit watchdog; a stuck transmitter leaves it armed.

### `struct Owed<O>` [@ANCHOR: radioctl:radioctl_core_tx_actor_owed]

A hold whose PTT-off is not confirmed: lease nonce, owner, hold number, whether `ended` is due, the attempt in flight, the next retry and the unkeys waiting for its result.

### `type OffAttempt` [@ANCHOR: radioctl:radioctl_core_tx_actor_off_attempt]

The off attempt under way (`try_off`), boxed so the actor can poll it beside its mailbox.

### `enum OffWaiter` [@ANCHOR: radioctl:radioctl_core_tx_actor_off_waiter]

An `unkey` or `unkey_hold` caller, answered with the next off result.

### `fn answer(self, off)` [@ANCHOR: radioctl:radioctl_core_tx_actor_off_waiter_answer]

Sends one waiting caller the off result: the error if the off was not confirmed, else 0 for `unkey` or true for `unkey_hold`.

### `async fn try_off(rig: RigHandle) -> Result<(), RigError>` [@ANCHOR: radioctl:radioctl_core_tx_actor_try_off]

PTT-off followed by a fresh PTT read. A read showing PTT on, or no answer, is an error. A rig whose PTT cannot be read is believed. A read abandoned for another emergency command is made again, at most four times in all.

### `async fn owed_turn(&mut self) -> bool` [@ANCHOR: radioctl:radioctl_core_tx_actor_owed_turn]

While an off is unconfirmed the off runs beside the mailbox. Before the first failure, key, Morse and retune requests wait; after it they are refused. Retries every second. Ends the actor, lease still out, only when every handle is gone and the link is down.

### `fn begin_off(&mut self, owed)` [@ANCHOR: radioctl:radioctl_core_tx_actor_begin_off]

Sets Unkeying and starts the first off with its read-back.

### `fn join_off(&mut self, waiter)` [@ANCHOR: radioctl:radioctl_core_tx_actor_join_off]

Adds an unkey to the outstanding off and ends the wait for a retry.

### `async fn off_done(&mut self, off)` [@ANCHOR: radioctl:radioctl_core_tx_actor_off_done]

Confirmed: `ended` if due, the lease returned, Idle. Not confirmed: queued Morse ended, `off_failed` told once, retry later. Waiting unkeys are answered either way.

### `async fn caught(broken, call)` [@ANCHOR: radioctl:radioctl_core_tx_actor_caught]

Every call into the policy or the lease client runs through this. A panic is caught, refuses what was asked, and ends any hold with the usual PTT-off; the actor goes on serving. A release or `ended` that panics is skipped. It needs `panic = "unwind"`; a process built to abort on panic relies on its own panic hook.

### `pub async fn key_hold_at(&self, epoch, owner)` [@ANCHOR: radioctl:radioctl_core_tx_actor_key_hold_at]

`key_hold_as` with the off epoch the caller read when the request arrived; an unkey since then refuses the key.

### `pub fn unkey_nowait(&self)` [@ANCHOR: radioctl:radioctl_core_tx_actor_unkey_nowait]

Posts an unkey without waiting or a runtime, for an emergency path that has sent its own PTT-off and needs the hold ended.

### `pub async fn send_cw_queued_at(&self, epoch, owner, pieces)` [@ANCHOR: radioctl:radioctl_core_tx_actor_send_cw_queued_at]

`send_cw_queued` with the caller's off epoch.

`TxPolicy::refuses_when_busy` (default false): true refuses a key that finds Morse alone being sent or a PTT-off in flight, instead of queueing it.

### `impl Drop for Actor` [@ANCHOR: radioctl:radioctl_core_tx_actor_drop_off]

An actor task that dies by a panic outside `caught` (`cw_time`, `refuses_when_busy`, or a fault in the actor itself) sends a PTT-off and a stop-Morse through the rig handle. It keeps the antenna lease, since no read has shown the radio unkeyed. A normal end (every handle dropped) does nothing here. A runtime that is shutting down cannot run the off; the rig's watchdog and unkey-on-stop remain. Test: `an_actor_that_dies_while_keyed_leaves_an_off_behind (tests/integration/tx_actor.rs)`.

### `fn drop(&mut self)` [@ANCHOR: radioctl:radioctl_core_tx_actor_drop_off_drop]

The guard above: does nothing unless the thread is panicking and a runtime is reachable.
