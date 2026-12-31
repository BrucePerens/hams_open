# 17. The transmit protocol: radio actors, switch leases and how they are proven

This chapter describes one protocol: how a program that keys a transmitter and a program that moves an antenna switch keep out of
each other's way, and how a "stop" always beats a late "start". It is written so that someone who has never seen radioctl can build
it, and so that a reviewer can check it against the models that prove it.

Status: the protocol and its two formal models are written and checked (**implemented** as models, in
`daemons/radioctl/models/tx_protocol/`). In the code it is **partly implemented**: the radio actor is in radioctl
(`radioctl-core`, `tx_actor`, section 3.7) and `radioctld` keys through it; radioctl has no switch owner with transmit leases, so
its station switches are still protected by the process-wide `tx_switch` lock (chapter [10](10-safety.md)). The hams.com relay is
being moved onto the actor. Nothing here has transmitted on hardware; the models are of the protocol, not of any radio.

## 1. The problem

A transmitter is keyed by sending it "PTT on" (PTT, push to talk). Before that command goes out, a program must check many things:
is the frequency allowed, is the radio busy, is the antenna ready. Those checks take time, sometimes seconds. While they run, other
parts of the program can decide the opposite: the operator lets go of the key, a watchdog (a timer that ends a transmission that
has gone on too long) fires, a kill switch is used. If the "PTT off" goes out first and the late "PTT on" goes out after it, the
radio keys although everyone has said stop. That is a race.

An antenna switch has the same problem from the other side. If a program moves the switch while a radio is transmitting through it,
the contacts arc (a hot switch) and the relay or the radio can be damaged. A program that only looks at "is the radio keyed now?"
and then moves can be beaten: the radio keys in the instant between the look and the move. A switch can also be shared by two radios
(SO2R, single operator, two radios), so the look must cover both.

The cure is the same in both cases. Do not check and then act. Make the check and the act one step that nobody can slip between, or
make the later step prove that nothing has changed.

## 2. Terms

| Term | Meaning |
|---|---|
| **Radio actor** | One task that owns one radio's port and its transmit rules. Everything that touches that radio is a message to it. |
| **Message** | A request or reply passed between tasks. It can arrive late, in a different order than it was sent, or (between processes) not at all. |
| **PTT-on, PTT-off** | The commands that key and unkey the transmitter. PTT-off is always safe and can be repeated without harm (it is idempotent). |
| **Off request** | Any request that the radio should stop transmitting: a release, a watchdog, a kill switch, an expiry. |
| **Off-only sender** | A part of the program that can only send PTT-off and never PTT-on: the watchdog, the kill switch, the sweep that runs when the program dies, the deadman timer of a modem. |
| **Epoch** | A counter per radio that goes up by one for every off request. |
| **Port critical section** | The short stretch of code in which the actor checks the epoch and writes PTT-on. Only one thread can be in it at a time. |
| **Switch owner** | One task that owns one external antenna switch (a relay board, a network switch box, an antenna matrix). It alone moves the switch. |
| **Transmit lease** | The owner's permission for one radio to transmit through the switch. While a lease is out, the switch does not move. |
| **Hot-switch delay** | The time to wait after a carrier (the radio-frequency signal) ends before the switch may move. |
| **Cooling** | The state of a lease whose radio has stopped, while the hot-switch delay runs. |
| **Maybe keyed** | A radio that something outside the protocol (a footswitch, VOX, a keyer line) may be keying. It blocks moves like a lease does. |
| **Nonce** | A number that names one attempt, so a late reply from an old attempt cannot be taken for the answer to a new one. |

## 3. The protocol

### 3.1 The radio actor

The actor has four working states and a dead one.

```text
Idle -- Key --> Arming -- lease granted, checks passed, port section --> Keyed
 ^                |                                                        |
 |        (Unkey, refusal, lease denied or timed out:                      | Unkey, a limit trips,
 |         back to Idle, PTT-on never sent)                                | or an off-only sender acted
 |                                                                         v
 +------------------ off confirmed, lease returned ------------------ Unkeying
```

The dead state, Dead, is where an actor that has panicked or been cancelled ends. A dead actor leaves one off request behind (see
section 3.2); it never sends anything again.

Messages the actor receives, all through one mailbox in the order they arrive:

| Message | Meaning |
|---|---|
| Key | Start a transmission. Carries the epoch read when the request was made. |
| Unkey | Stop. Sent by the normal release path. Also raises the epoch. |
| Off notice | An off-only sender has sent PTT-off. A hint only: see below. |
| Grant, Deny | The owner's answer to the actor's lease request. Carries the nonce. |
| Retune, Read, SendCw, level changes | Everything else that touches the radio. They are messages so that the state machine, not a lock, decides if they are allowed (a retune is refused while Keyed). |

Rules of the actor:

1. In **Arming** the actor does its checks (is this frequency and mode allowed, is the duty cap reached, is the protection latch
   set), asks the switch owner for a lease, waits for the answer, and then enters the port critical section. Every step is an
   `await`, and the actor listens to its mailbox while it waits. An Unkey that arrives during Arming moves the actor to Idle and
   returns the lease unused. PTT-on is never sent.
2. In **Keyed** the actor repeats its limit checks about once a second and sends its own PTT-off when one trips. A second Key while
   Keyed changes nothing: the first key-on's clock goes on.
3. In **Unkeying** the actor sends PTT-off, waits for the radio to confirm, and only then returns the lease with a message that
   says "PTT-off confirmed". A failed PTT-off is repeated; the lease stays out.
4. An **Off notice** is never believed on its own. The actor reads the radio's PTT state first. (A model counterexample, section
   6.5, is why: an old notice made the actor think the radio was already off.)
5. An Unkey that finds the actor Idle still sends PTT-off. It costs one command and removes a class of mistakes.

### 3.2 The port critical section and the epoch

This is the heart of the protocol. Four parts:

1. Every radio has an epoch, a counter that only goes up.
2. A **key request reads the epoch when it is made**, before any waiting, and carries the value (its snapshot).
3. An **off request first raises the epoch**, then takes the port lock, then sends PTT-off, then lets go of the lock. An off sender
   never sends PTT-off without taking the lock, even after a long wait. (Code that sends the off anyway after a timeout, as the
   relay's unkey does today after 1.5 seconds, is exactly what this rule removes.)
4. The **actor sends PTT-on only inside the port lock**, and only after it has compared its snapshot with the current epoch: if they
   differ, an off request has been made since the key request, and the actor sends nothing and goes to Idle. The lock is held for
   that one check and one write, nothing else, and the write has a time limit (the call timeout).

Why this is enough. Look at any off request R and the actor's PTT-on write W.

- If W's check ran before R raised the epoch, then W is inside the lock when R tries to take it, so R's PTT-off comes after W. The
  off follows the on.
- If W's check ran after R raised the epoch, the check sees the change and W is never sent.

There is no third case, because the check and the write are both inside the lock and the raise comes before R takes the lock. This
is invariant I1 (section 4).

A new key request made after R is a new request. It reads the new epoch and may key. Nothing here says "never key after an off".

**Two processes.** The hams.com relay keeps its radios in a separate "device worker" process and talks to it over a socket, one
connection per call. Two calls can arrive in either order. So the epoch has two parts: the relay raises `relay_epoch` for each
off call and puts the new value in the call; the key call carries the value read when it was made. The worker keeps the highest
relay value it has seen, and a local counter that its own off-only senders raise. The port section checks both: the key's value is
not below the highest relay value seen, and the local counter has not moved since the key request reached the worker. A late key
whose off already arrived is refused. A key whose off is still in the post is sent and then followed by the off. The model checks
this two-counter form.

**Armed before the write.** The watchdog is armed inside the port section, before PTT-on is written, not after it succeeds. A
carrier that starts and then loses its actor is therefore always timed. Independently, an actor that dies (panics, is cancelled)
leaves one off request behind, so its own carrier does not outlive it. The models show each of the two is enough for the
invariant it protects; both are kept.

### 3.3 Switch owners and transmit leases

An antenna switch that is outside the radio (a relay board, a network switch, an antenna matrix) has exactly one owner. The owner
keeps, for the switch:

- the position, and a move state: **Idle**, **Moving**, or **Settling** (the time the contacts need to settle after a move);
- one lease slot for each radio that can use it: **Free**, **Granted**, **Expired**, or **Cooling**.

A radio actor that wants to transmit sends the owner a request "lease for my antenna path, attempt N". It holds no lock while it
waits. The owner follows four rules.

1. **Grant only when the switch is not moving.** If the move state is Moving or Settling, the owner answers Deny. (A Deny is not an
   error: the actor may retry for a short time, as the code's antenna gate does with its 2 second hold, or refuse the key-on with
   the reason.)
2. **Move only when no lease is out.** A move starts only if every lease slot of the switch is Free (not Granted, Expired or
   Cooling) and no "maybe keyed" source is reported. A request to move that cannot start is refused with a message.
3. **Get the lease back only after PTT-off is confirmed and the hot-switch delay has passed.** The actor returns the lease with a
   message that says PTT-off is confirmed. The owner moves the slot to Cooling, waits the hot-switch delay, and then to Free. A new
   request for a Cooling slot is granted at once: a new carrier on the same path does not need the switch to move.
4. **A lease that is never returned expires.** If a lease stays Granted longer than the longest transmission that is legal (the
   watchdog limit plus one call timeout plus a margin), the owner marks it Expired and asks for an emergency unkey of that radio.
   The request carries the lease's nonce. Only the confirmation with that nonce moves the slot to Cooling. If the confirmation
   does not come, the owner asks again. So a lease from a dead or silent radio ends only after an emergency PTT-off and the
   delay, and a lost message cannot strand it.

**SO2R.** Two radios on one switch are two lease slots with one owner. Rule 2 says "every lease slot", so either radio keyed or
cooling blocks a move for both. No extra mechanism is needed.

**Why a lease and not "look at the keyed state".** The owner is one task. Once it has said Granted, that is state inside the owner,
before the radio has sent anything. A request for a move that arrives a moment later sees the lease and is refused. There is no
gap between "the radio was allowed" and "the radio is keyed" in which a move can fit.

**A radio's own antenna ports** are not leased. The radio actor owns them, so "select antenna" and "key" are two messages to the
same task and it orders them.

### 3.4 Keying sources outside the actor

- **Anything that keys through radioctl** (a console, a modem, a Winlink session, CW sent with the radio's keyer) sends Key and Unkey
  messages to the actor and meets the same checks, lease and epoch. CW with the radio's keyer holds its lease for the length of
  the text plus its estimated end, because the PTT read does not show internal-keyer CW (chapter [10](10-safety.md), "Switching
  under RF").
- **A serial line that keys a radio** (RTS or DTR, a WinKeyer emulation) asks for a lease like a radio does, before it asserts the
  line, and returns it after the line is released and the delay has passed.
- **Keying radioctl cannot see** (VOX, a front-panel key, a hardware footswitch) cannot be stopped or predicted. It is counted as
  "maybe keyed" once something reports it, and a "maybe keyed" source blocks moves. See section 5 for the window that stays.

### 3.5 One transmission, step by step

```text
1. A caller makes a key request. It reads the radio's epoch (say 7) and sends Key(7).
2. The actor takes Key(7) from its mailbox, state Arming. It does its checks.
3. It sends the owner "lease request, attempt 3". The owner is not moving, so it marks the slot Granted(3) and answers Grant(3).
4. The actor takes the port lock. It reads the epoch: still 7. It arms the watchdog, writes PTT-on, and lets go of the lock. Keyed.
5. The caller sends Unkey. The epoch becomes 8. The actor takes Unkey from its mailbox: state Unkeying.
6. The actor writes PTT-off, reads the radio and sees it is off, and sends the owner "return attempt 3, PTT-off confirmed".
7. The owner marks the slot Cooling. After the hot-switch delay it marks the slot Free. A move may now start.
```

If, between steps 2 and 4, a kill switch had raised the epoch to 8, step 4 would have found 7 and 8 differ and gone back to Idle. If
the kill switch had acted after step 4, it would have waited for the lock at step 4, and its PTT-off would have come after the
PTT-on. If the actor had died after step 3, the owner's expiry rule (3.3, rule 4) would have asked for an emergency PTT-off and
freed the lease after the delay.

### 3.6 How the relay builds the actor: decide, apply, effects, and tokens

The hams.com relay's first per-radio actor was written as three layers, with no new dependency. It has since been replaced by radioctl's
`tx_actor`, which does not have these types; this section is kept as a description of the typed design.

- **`decide(&State, &Msg) -> Option<Event>`** is pure. It makes every check before keying, every refusal (a second Key while Keyed, a write for an older epoch, a late lease or gate answer) and every "ignore this" (an unkey that names an older carrier). It does no I/O and reads no clock; a time would arrive as data in the message.
- **`apply(State, Event) -> Applied`** is pure. The states are `Idle`, `Arming`, `Keyed`, `Unkeying` and `Dead`; each holds only its own data (an `Arming` key-on holds the lease it has so far, a `Keyed` one holds its lease, its open gate and its epoch). A transition takes its source state by value (`begin_unkey(Keyed) -> Unkeying`). The matches have no `_ =>` arm, so a new state or event is a compile error until every case is decided. Rule 5 (an unkey in `Idle` still sends PTT-off) is the explicit event `OffRequestedIdle`.
- **The effect loop** is the only code that does I/O: lease requests and returns, the gate, PTT-on, PTT-off, reading PTT back. It looks at the priority lane before each effect, so an unkey that arrives while a key-on is arming runs before the next step and PTT-on is never sent (section 3.1). The result of each effect goes back in as a message to `decide`. Every event is logged as text, so every key, unkey and refusal can be read afterwards.

The rules that can be made types were:

- A `Lease` is not `Clone` or `Copy`, has no public constructor, and is made only from a `Grant` whose nonce is the one asked for.
- A `GateOpen` is made only where a `Gate` says it opened.
- The one function that sends PTT-on takes the port, a lease and an open gate. The raw command needs a `PttOnSeal` that only the port module can make.
- A lease goes back only through one function that takes the `Lease` and a `PttOffConfirmed`, and a `PttOffConfirmed` is made only from a radio read that shows PTT off.

Compile-fail tests showed that PTT-on without a lease, a cloned lease and a return without a confirmed off do not compile. What types cannot say (whether the radio really unkeyed, timeouts, messages arriving while the actor waits) stays with the model and race tests in section 6.

### 3.7 radioctl's own actor, and where it differs

`radioctl_core::tx_actor` is the mechanism of sections 3.1 and 3.2 over one rig handle. The caller supplies its rules through two
traits: `TxPolicy` (asked before a key-on, again while keyed, and before each piece of a queued Morse message; hooks tell it when a
carrier starts and ends) and `LeaseClient` (asks for the antenna path before PTT-on and gives it back after the off is confirmed).
`NoLease` is the lease client for a radio with no external switch. `radioctld` uses it, with a policy that requires an open
transmit gate and a live link. Its tests drive it on the virtual rig with a fake policy and a fake switch owner.

It differs from the description above in these ways:

- The states are Idle, Arming, Keyed, Cw (Morse through the rig's keyer) and Unkeying. There is no Dead state.
- The epoch and the port critical section are in the rig actor (`set_ptt_on_if`), so the transmit actor has no port lock.
- A lease is an awaited call, not Grant and Deny messages. The owner's side of section 3.3 (rules 1 to 4: move states, expiry, the
  hot-switch delay) is not in radioctl.
- There is no Off notice. `unkey_nowait` sends PTT-off again and reads it back, and an optional heartbeat read ends a hold whose
  radio says it is not keyed.
- A Key while Keyed is checked, writes PTT-on again and moves the hold to the new owner. The time limit's clock goes on.
- A panic in a policy or lease call ends the hold with a PTT-off. Behind that is the rig actor's transmit watchdog.

## 4. How it is kept from going wrong

| Invariant | Statement | What enforces it |
|---|---|---|
| **I1** | No PTT-on is sent after an off request was made (after the key request) without a later PTT-off. | The epoch raised before the lock; the snapshot read at submit; the check and the write in one lock; no off sender bypasses the lock; a dying actor leaves an off request behind; the actor reads the radio before it believes a notice. |
| **I2** | No switch move starts while any radio on that switch may be keyed or is inside its hot-switch delay. | One owner; move only with every slot Free and no maybe-keyed report; the lease returns only after a confirmed PTT-off and then the delay; a dead radio's lease ends only after an emergency PTT-off and the delay; a confirmation counts only for the lease it was asked for (nonce). |
| **I3** | No PTT-on is sent while the radio's antenna path is moving or settling. | The owner grants no lease while Moving or Settling; the actor writes PTT-on only holding a lease. |
| **I4** | The carrier never lasts longer than the watchdog limit plus one call timeout, plus one call timeout for each PTT-off write that fails before one succeeds. | The watchdog is armed inside the port section, before PTT-on, and is an off-only sender that does not wait for the actor; the lock is held for one bounded write. |
| **R** (no wedge) | From every reachable state, with no new input and no new fault, the protocol reaches a settled state: every actor idle or dead, no carrier, no lease out, nothing moving. | Expiry of unreturned leases; the owner asks again for a lost confirmation; every wait has a time limit. |

"Off request" in I1 means one that reached the program that holds the radio. An off message that is lost for good is not covered by
I1; the sender repeats it, and I4 and lease expiry cover the meantime.

## 5. The windows that remain, and why they are acceptable

1. **A serial command already in flight.** A PTT-on that the radio's own actor has already begun to write cannot be taken back. A
   PTT-on that is still queued, or waiting on spacing, is not a window any more: `RigHandle` counts every unkey and stop-Morse
   (`off_epoch`, bumped when the off is submitted, before it jumps the queue), a caller that means to transmit passes the value it
   read to `set_ptt_on_if` / `send_cw_if` / `execute_if_epoch`, and the actor compares right before it writes and refuses with
   `ErrorKind::Superseded`. radioctld reads the epoch when a key or Morse request arrives. What is left is the one command
   being written, and radioctl follows any unanswered key command with an unkey at once. The model finds the old window when it is
   allowed (`inflight_after_death`) and a test records it; the real-code tests are `a_queued_key_on_with_the_epoch_is_dropped_by_the_unkey_that_jumped_it`
   (core) and `an_unkey_from_another_client_beats_a_key_that_was_already_on_its_way` (radioctld).
2. **Keying radioctl cannot see.** A VOX circuit, the front-panel key or a hardware line can start a carrier before anything reports
   it. The model finds this too (`ext_unreported`). Once it is reported, moves are blocked. Where a switch or amplifier could be
   damaged, add a hardware PTT inhibit or a sequencer (chapter [10](10-safety.md)).
3. **A PTT-off that keeps failing.** I4's bound grows by one call timeout for every failed PTT-off write (the model checks this with
   one failure). A radio that never answers keeps its carrier until the retry ladder or a person ends it. The lease stays out the
   whole time, so the switch stays frozen. That is the safe direction. The relay on main does not keep the lease yet (section 6.7,
   finding 12).
4. **A radio that keeps radiating after PTT-off** (a slow amplifier relay, a keyer tail). The hot-switch delay starts when PTT-off
   is confirmed, not when the last RF leaves. Set the delay for the slowest equipment on the path.
5. **Process death.** A killed program cannot run anything. Leases are in memory and are gone with it; the existing restart pass
   unkeys every radio it recorded before anything else starts.

## 6. How it is proven

Two models, both in `daemons/radioctl/models/tx_protocol/`, a standalone crate that uses only the `loom` and `stateright` crates and
no radioctl code.

### 6.1 What a model checker does

A model checker takes a small description of a system, tries every order in which its steps can happen, and checks a stated rule
in every state it reaches. If a rule fails it prints the sequence of steps that led there (a counterexample). It does not sample;
within its bounds it is exhaustive. It proves nothing outside its bounds and nothing about code that differs from the model, so
the bounds and assumptions below matter as much as the results.

### 6.2 The loom model: the port critical section

`loom` runs ordinary threaded Rust code under every thread schedule and memory-ordering behaviour it models. The model has one
actor thread (read snapshot, take lock, check epoch, write PTT-on) and one or more off senders (raise epoch, take lock, write
PTT-off), and a serial line that remembers the last command. After all threads finish, if an off request was made the last command
must be PTT-off. That is I1 for the critical section.

| Case | Bound | Result |
|---|---|---|
| One actor, one off sender | every interleaving | holds, 735 interleavings |
| One actor, two off senders | at most 3 forced thread switches (loom's advice for three or more threads; the unbounded run did not finish in 10 minutes) | holds, 27 218 interleavings |
| A key request made after the off request | every interleaving | keys, as it must |
| No epoch raise | every interleaving | **caught** |
| Check outside the lock | every interleaving | **caught** |
| Off sender that sends anyway if the lock is busy | every interleaving | **caught** |
| Snapshot read when the actor starts, not at submit | every interleaving | **caught** |

`loom` treats sequentially consistent atomics as acquire-release. A lock-free handshake that depends on sequential consistency (a
flag set before reading the counter, with the off sender reading the flag after raising it) cannot be checked with it, and is not
claimed. The first draft tried one and failed under `loom` for that reason. The protocol uses a lock.

### 6.3 The stateright model: the whole protocol

`stateright` explores every reachable state of a state machine. The model (`src/protocol.rs`; its header is the exact statement)
contains:

- one or two radio actors with the states of section 3.1 and a mailbox each;
- the epoch counters of section 3.2 in the two-process form, the port lock, the watchdog, and the off-only senders (a watchdog
  force-off, a local kill switch, a kill sent from the relay side, a drop guard when an actor dies);
- one switch owner with a position, move state and one lease slot per radio (section 3.3), including expiry, the tagged emergency
  unkey and its retry;
- a message set between relay, worker and owner. Any message in it can be delivered in any order (delay and reordering). Key,
  lease, return and confirmation messages can be dropped (loss, within a budget). Off requests are never lost, matching the
  statement of I1;
- a physical layer: whether a carrier is up, how long, and the hot-switch time left after it ended;
- inputs and faults, each with a budget so the space stays finite: key requests, soft unkeys, relay kills, local kills, actor
  deaths, switch moves, lost messages, failed PTT-off writes, and rig-side keying that is reported before it starts.

**Time.** Time is discrete. A `Tick` step advances every timer by one unit. A timer that the real system must obey promptly (the
watchdog, an off waiting for the port, a PTT-on write) disables `Tick` while it is overdue; everything else may take any number of
ticks. With the watchdog limit W = 2, the call timeout C = 1, the hot-switch delay 1 and the settle time 1, I4 reads: no carrier
older than 3 ticks.

**What is checked.** I1 (a state predicate comparing the key's snapshot with the epochs), I2 and I3 (sticky bits set at the step that
would violate them), I4 (a carrier age), reachability checks that make sure the model is not empty (a carrier happens; two radios
are keyed at once; a move completes; a lease expires), and R. R is checked by a second pass: it builds the whole reachable graph,
keeps only the steps of the protocol itself (no new input, no new fault), and checks that every state can reach a settled state.

| Run | Bound | Result |
|---|---|---|
| One radio, I1 to I4 | one key, one soft unkey, one relay kill, one local kill, one actor death, one move, one lost message | holds; 9 033 183 states |
| Two radios on one switch (SO2R), I1 to I4 | one key each, one actor death, one move | holds; 20 362 359 states |
| One radio, one failed PTT-off write, I1 to I4 | as above without soft unkey and loss; the failed write takes one call timeout, then the off is sent again | holds; 738 892 states |
| One radio, rig-side keying that is reported, I1 to I3 | one such key | holds; 115 316 states |
| R, one radio | key, relay kill, local kill, death, move, one lost message | every state recovers; 671 478 states |
| R, two radios | two keys, one move, slow actors | every state recovers; 10 516 069 states |

Assumptions and limits. The model has radios that differ only by number; it does not model a particular radio's protocol or timing.
Its time is ticks, not seconds. Budgets are small (one of each fault); a bug that needs two deaths is outside the bound. Message
loss does not apply to off requests. A write that the radio's own actor has begun cannot be undone (section 5, item 1). The
explored state counts are those the checker printed for the run recorded with this chapter.

### 6.4 The broken variants

A check that cannot fail proves nothing. Each of these changes exactly one rule, and a test asserts that the checker finds the
violation. The counterexample is printed with `-- --nocapture`.

| Variant | Violates | How it is caught |
|---|---|---|
| Actor does not compare the epoch inside the lock | I1 | stateright |
| Snapshot read when the actor dequeues, not when the request arrives | I1 | stateright, loom |
| Off sender sends anyway when the port is busy | I1 | stateright, loom |
| Epoch not raised by an off request | I1 | loom |
| Epoch checked outside the lock | I1 | loom |
| A dying actor leaves no off request | I1 | stateright |
| Owner moves the switch with a lease out | I2 | stateright |
| Actor returns the lease before PTT-off is confirmed | I2 | stateright |
| Owner skips the hot-switch delay | I2 | stateright |
| Owner frees an expired lease without an emergency PTT-off | I2 | stateright |
| A confirmation that is not tied to its lease | I2 | stateright |
| Owner grants a lease while the switch moves | I3 | stateright |
| Watchdog armed after PTT-on, and a dying actor leaves nothing | I4 | stateright |
| Owner never asks again for a lost confirmation | R (stuck states) | stateright |
| Owner never expires a lease | R (stuck states) | stateright |
| A PTT-on already in the serial path lands after the actor is gone | I1 (the window of section 5, item 1) | stateright, expected |
| Rig-side keying that nobody reports | I2 (the window of section 5, item 2) | stateright, expected |

### 6.5 Counterexamples the checking found, and what changed

| Found | What went wrong | Change to the protocol |
|---|---|---|
| By design review, and shown by the "not tied to its lease" variant | A confirmation of an off that had finished before a new lease was granted moved the new lease to Cooling, and the switch could move under the new key. | The owner's emergency unkey request carries the lease nonce. Only an Expired lease with that nonce accepts the confirmation. The actor's return carries the nonce. |
| stateright, I1 | The actor, Keyed, believed an old "off done" notice from an earlier off, went Idle, and then treated a real Unkey as nothing to do. The carrier stayed up. | The actor reads the PTT state before it believes a notice. An Unkey that finds the actor Idle still sends PTT-off. |
| stateright, R | A lost confirmation left a lease Expired for ever, because the owner asked only once. | The owner asks again while the confirmation has not come. |
| loom, first draft | A lock-free flag handshake failed. The tool treats sequentially consistent atomics as acquire-release, so this was the tool's limit. | The protocol uses a lock, and says so. |

### 6.6 Re-running the proofs

From the root of the repository:

```text
cargo test --release --manifest-path daemons/radioctl/models/tx_protocol/Cargo.toml -- --test-threads 2
```

It takes about three minutes on an 8-core machine once built, and a few gigabytes of memory. Add `-- --nocapture` to see state counts
and counterexample paths. The crate fetches `loom` and `stateright` from crates.io; nothing else is needed. The two files to read are
`src/port.rs` (the loom model, about 150 lines) and `src/protocol.rs` (the stateright model; the header comment states the model).

Change the model first when the protocol changes. If a broken variant stops being caught, the model has become too weak.

### 6.7 The relay's keying layer today, and with key tokens

The model of sections 6.3 to 6.6 is the proposed protocol. It never contained the parts of today's relay that decide who owns a
carrier outside the radio actor: the transmit-hold table (`TxHolds`), the SDR transmit path, the antenna lease across a failed
PTT-off, and the rotator's Stop. The race review of 2026-12-08 found bugs there that the protocol model could not see. A second
`stateright` model (`src/keying.rs`, `tests/keying.rs`) has those parts, each cut down to the steps that decide whose carrier a
call ends. Every rule the review found broken is a switch: `Cfg::current()` is the code on main (all off), `Cfg::fixed()` is the
key-token design (all on). The design: whoever keys keeps the token the key-on returned and hands it to every unkey, release and
confirm, instead of reading the state again later.

What it contains: a CAT rig with a generation (bumped by each key-on and each successful unkey); hold A (claim, key-on, confirm,
release "unless re-keyed") and a second keying source B on the same rig; a worker hang during a rig call; one keying with the
antenna lease whose PTT-off may fail and is then retried; two SDR starts by one owner on a radio in shared receive (claim, grant,
running map, the pump's end with its `Unclaim` and `Done` guards in either field order), a safety revoke and a hold release that
runs late; a rotator goto (stop counter read at entry, a rotator read, the move write) and a Stop.

| Property | Statement |
|---|---|
| K1 | A hold's release never unkeys a carrier that another source keyed after the hold's own key-on and still wants. |
| K2 | The `TxHolds` table is never locked behind a rig call that does not return. |
| L1 | The antenna switch never moves while a carrier may be up (I2 with failed PTT-off writes). |
| S1 | An SDR carrier is ended only by its own end, its own release or a safety revoke. |
| S2 | An SDR sink is keyed only under a valid grant. |
| S3 | A valid SDR grant exists only while the radio is held exclusively. |
| R1 | No rotator move is written after a Stop that was requested after the goto began. |

| Finding (review) | Counterexample against main | Fix in the model | Result with the fix |
|---|---|---|---|
| 8a `confirm` reads the generation later | A keys, confirms; B keys; A's read records B's generation; A's release unkeys B (K1) | `confirm` takes the key-on's token | holds |
| 8b rig call under the table lock | A's confirm reads a device-worker rig that hangs while holding the table (K2) | same | holds |
| 9 stale `SdrKeyHandle::unkey` | transmission 1's hold release is in flight; 1 ends; 2 starts and keys; 1's release runs and unkeys the sink under 2 (S1) | unkey acts only when it flips its own grant from valid to invalid | holds |
| 10a same-owner double start | starts 1 and 2 both claim; 2 runs; 1 is refused and gives the claim back by owner, which ends 2 (S1) | the start mutex (#14239) | holds |
| 10b `Unclaim` by owner | with `Done` dropped before `Unclaim`: 1 ends, 2 starts on 1's claim, 1's `Unclaim` ends 2 (S1) | `Unclaim` gives back only its own claim; a start that runs on another start's claim takes it over | holds, also without the start mutex |
| 12 failed PTT-off frees the lease | key, PTT-off fails, `close_gates` frees the lease, the switch moves under the carrier (L1) | keep the lease until an off succeeds | holds |
| 18 rotator Stop checked at entry | goto, Stop, the move is written after the Stop (R1) | check the stop counter under the I/O lock at the write | holds |

Bounds: one radio; one claim and key-on of A and one of B; one hang; two failed off writes and one move; two SDR starts, one
revoke, one late hold release; one goto and one Stop. The whole fixed model is 405 120 states (762 240 with the start mutex
off and the guards swapped) and the whole file runs in about 3 seconds. Each finding's counterexample is printed with
`-- --nocapture`.

What it does not show. It models the code's ownership decisions, not the code; the conformance replay (proposal step 8) ties the two. "Takes it over"
in 10b is the model's choice of how a start that runs on another start's claim gives it back; any rule that keeps S1 and S3
does. B is reduced to one key and one unkey of its own carrier.

### 6.8 Tying the code to the model: the conformance replay

A model proves things about the model. `tests/traces.rs` exports the keying model's counterexamples as event lists in
`traces/keying.json`, cut at the step that breaks the property, and fails when the committed file is not what the model produces
now (`TX_PROTOCOL_WRITE_TRACES=1` rewrites it). The relay keeps a copy and replays each trace marked `"replay": "yes"` through its
own code with the test doubles it already has: the virtual rig behind `RadioctlRig` (wrapped so a test can hold its generation
read, which is how a confirm that is still reading is replayed), a virtual SDR sink behind the arbiter, the antenna hub with its
test PTT-off fault, and a scripted rotator backend. After every step the replay checks the trace's property on what the code
did (whose carrier is up, whether the lease is out, what the rotator was sent). A trace that main still fails is marked
known-failing (`#[ignore]`, with the to-do that fixes it) and is switched on by that fix. Traces whose interleaving is inside one
call (the double start inside `start_claiming`, `PumpJob`'s field order) cannot be driven from outside and say so in the file.

The models run in the round's `cargo test` step (`check_cargo_test.py`, with `--release`); the replay runs with the relay's
own tests.

### 6.9 The relay's radio actor today (step E)

The proposed protocol of section 3 is now the relay's own structure for CAT rigs. What changed in the code, in the words of this
chapter:

- **One actor per radio.** `RadioctlRig` sends every key, unkey, retune, CW message and emergency off as a message to that radio's
  actor thread. The old port lock is gone; the actor is the only writer of the radio's port.
- **The epoch lives in the actor's handle.** The live carrier epoch that used to be a counter on `RadioctlRig` is one cell in the
  actor's `Handle`. Only the actor thread writes it (when a key-on settles); the transmit-hold table and the watchdog only read it.
- **Stop-CW is a message.** `StopCw` goes through the priority lane and ends a CW key-on that is arming or keyed. It never ends a PTT
  carrier. The count of CW stops lives in the handle (raised by `StopCw`, by an emergency off, and by an unscoped unkey, not by the
  scoped unkey that is a message's own end). A CW message reads the count before its first ask and in every wait and chunk, so a
  stop that lands in between is seen. The process-wide abort counters of serial-line and WinKeyer CW were replaced by the same
  per-radio count.
- **No helper threads for the keyed-state rechecks.** The retune and protection rechecks run on the actor's tick while it is Keyed.
- **The key owner is an argument.** The session that asked for a key-on travels in the message, not in a thread-local.
- **Device worker.** The off epoch crosses the worker socket (section 3.2, "Two processes"): a key-on an off has overtaken is refused.
- **A removed radio is put off first.** When a radio is removed from the configuration its PTT-off is sent before the relay forgets
  that it was keyed.
- **One writer, checked by a scan.** A source scan fails the build when any file other than the radio's actor and the SDR arbiter
  writes the raw PTT or opens a transmit stream (the native TNC and the remote-rig client included).

The race-forcing tests for each point use barriers and per-round repetition rather than sleeps, and run with fake radios only.

## 7. A checklist for an implementer

1. One task owns each radio and each external switch. Nothing else writes to the radio's port.
2. A key request reads the epoch at the moment it is made, before any waiting, and carries it.
3. Every off request raises the epoch, then takes the port lock, then sends PTT-off. No timeout turns that into "send anyway".
4. PTT-on is written only inside the port lock, only after comparing the snapshot with the epoch, and the write has a time limit.
5. The watchdog is armed inside the lock before the write. An actor that exits for any reason leaves an off request.
6. Hold no lock while waiting for another task. Ask the owner by message.
7. A lease request names the attempt. Ignore any reply that names another.
8. A lease comes back only with "PTT-off confirmed". The owner then waits the hot-switch delay.
9. A lease that does not come back expires and is ended by an emergency PTT-off that names the lease, repeated until confirmed.
10. Count anything you cannot control (VOX, a footswitch) as "maybe keyed", and add a hardware inhibit where the switch matters.
11. Trust the radio's PTT read, not a notice.
