# tx_protocol: formal models of radioctl's transmit protocol

Two small models of the protocol in [manual chapter 17](../../docs/manual/17-transmit-protocol.md). Read that chapter first: it
says what the protocol is, which invariants it keeps (I1 to I4 and "no wedge") and what these models do and do not prove.

This crate stands alone. It is not in the radioctl workspace, depends on no radioctl or hams.com code, and is never built into a
binary. Its only dependencies are `loom` and `stateright` from crates.io.

## Run

```text
cargo test --release --manifest-path daemons/radioctl/models/tx_protocol/Cargo.toml -- --test-threads 2
```

About three minutes on 8 cores after the build. The state-space tests use up to 8 threads each and a few gigabytes of memory; run
them with `--test-threads 2` so they do not fight for the machine. `-- --nocapture` prints the state counts and every
counterexample path.

## Files

- `src/port.rs`, `tests/loom_port.rs`: the PTT-on critical section and the hand-off to an off-only sender, checked by `loom` over
  every thread interleaving. Proves I1 for that section.
- `src/protocol.rs`, `tests/protocol.rs`: the whole protocol (radio actors, one switch owner, leases, off-only layers, delayed and
  lost messages, actor death) as a `stateright` model. The header comment of `protocol.rs` is the exact statement of what is
  modelled. `Cfg::design()` is the protocol; each other switch in `Cfg` breaks one rule and a test shows the checker catches it.
- `src/keying.rs`, `tests/keying.rs`: the relay's keying layer beside the protocol (the `TxHolds` table, SDR grants and the
  exclusive claim, the antenna lease across a failed PTT-off, the rotator Stop) as a `stateright` model. `Cfg::current()` is the
  code on main and each finding of the 2026-12-08 race review is a counterexample against it; `Cfg::fixed()` is the key-token
  design and holds. Seconds to run.
- `tests/traces.rs`, `traces/keying.json`: the keying counterexamples as event lists for the relay's conformance replay (manual
  17 section 6.8). `TX_PROTOCOL_WRITE_TRACES=1` rewrites the file.
- `tests/actor_traces.rs`, `traces/tx_actor.json`: the I1 counterexamples of the broken variants (no counter check, snapshot at dequeue, off sender bypassing the lock) as event lists. radioctl-core's `tx_actor` tests replay their inputs on the real transmit actor (virtual rig, fake policy and switch owner) and require the radio to end unkeyed. `TX_PROTOCOL_WRITE_TRACES=1` rewrites the file.

## Changing the protocol

Change the model first, run it, then change the code. A new rule that the model does not need is a rule to question. A broken
variant that is not caught means the model is too weak to trust: fix the model, not the test.

## Data structures

### `ProbeHold` [@ANCHOR: radioctl_station_struct_probe_hold]

`crates/radioctl-station/src/manager.rs`. Ends a `RadioManager::hold_probe` hold when dropped, unless a CAT result has already replaced it. `mgr` is the radio manager and `radio` the device whose probe time was pushed to the far future. On drop, a still-held probe time is set to now plus the probe interval, so probing resumes.

### `Cfg` [@ANCHOR: radioctl_models_struct_keying_cfg]

`models/tx_protocol/src/keying.rs`. Budgets and switches of one keying-model run; a budget of 0 leaves that part out. `cat`, `hangs`, `lease`, `off_fails`, `selects`, `sdr_starts`, `revokes`, `hold_releases`, `gotos` and `stops` bound the events. `confirm_token`, `grant_scoped_unkey`, `unclaim_by_claim`, `keep_lease_on_failed_off`, `stop_checked_at_write`, `serial_start` and `done_before_unclaim` each switch one fix on; all off models the unfixed code.

### `A` [@ANCHOR: radioctl_models_struct_keying_hold_a]

`models/tx_protocol/src/keying.rs`. Where hold A on the CAT rig stands: `Idle`, `Claimed`, `Keyed` with `tok`, the generation the key-on returned, `Reading` (the confirm that reads the rig's generation while the table lock is held), `Confirmed` with `kg`, the generation it will release, and `Done`.

### `B` [@ANCHOR: radioctl_models_struct_keying_source_b]

`models/tx_protocol/src/keying.rs`. Where source B, the second keyer of the same CAT rig, stands: `Idle` before it keys, `Keyed` while its carrier is meant to be up, and `Done` once it has unkeyed. It exists so the model can show hold A cutting another source's carrier.

### `L` [@ANCHOR: radioctl_models_struct_keying_lease]

`models/tx_protocol/src/keying.rs`. The state of the keying that holds the antenna lease: `Idle` before it keys, `Keyed` while the carrier is up, `Retry` when its PTT-off failed and an off is still owed, and `Done` once the off has succeeded. The switch must not move while the carrier is up.

### `T` [@ANCHOR: radioctl_models_struct_keying_sdr_start]

`models/tx_protocol/src/keying.rs`. One SDR transmit start. `Idle`; `Claimed` (exclusive claim taken, `ws` saying the radio was in shared receive so this start gives it back); `Pumping` (keyed and feeding samples); `Ending` (unkeyed, with `unclaimed` and `done` saying which of the two guards have been dropped); and `Finished`.

### `Mode` [@ANCHOR: radioctl_models_struct_keying_mode]

`models/tx_protocol/src/keying.rs`. The SDR radio's ownership mode. `Shared` is shared receive. `Excl(c)` means the one owner holds it exclusively, and `c` is the number of the start whose claim it is, or 0 when no claim is recorded, which is the unfixed design where any start may give it back.

### `G` [@ANCHOR: radioctl_models_struct_keying_goto]

`models/tx_protocol/src/keying.rs`. The rotator's goto in progress: `Idle` before it is asked, `Reading` while the position is read, holding `snap`, the stop counter seen at that time, so a Stop pressed meanwhile can be noticed, and `Done` once the move was written or abandoned.

### `St` [@ANCHOR: radioctl_models_struct_keying_state]

`models/tx_protocol/src/keying.rs`. The whole state of the keying model. CAT: `gen`, `carrier`, `a`, `b`, `hung`, `hangs_left`. Lease: `l`, `lcar` (carrier up), `lease_out`, `fails_left`, `selects_left`. SDR: `t`, `mode`, `valid`, `active`, `sink`, `running`, `start_lock`, `revoked`, `rel_inflight`, `revokes_left`, `rels_left`. Rotator: `stop_gen`, `g`, `moving`, `stops_left`. `viol` holds sticky violation bits (1 K1, 2 L1, 4 S1, 8 R1); any set bit fails a property.

### `Ev` [@ANCHOR: radioctl_models_struct_keying_event]

`models/tx_protocol/src/keying.rs`. One step of the keying model. CAT steps of hold A and source B and a worker hang; lease keying, successful or failed PTT-off, its retry and a switch `Select`; SDR `Begin`, `Run`, `End`, `Revoke`, `HoldRelease`, `HoldReleaseRun`, `Unclaim` and `DoneDrop` carrying the start number 1 or 2; and rotator `Goto`, `GotoWrite` and `Stop`.

### `Keying` [@ANCHOR: radioctl_models_struct_keying_model]

`models/tx_protocol/src/keying.rs`. The keying model itself, the value handed to the Stateright checker. Its only field, `cfg`, holds the budgets and fix switches of the run; the states, actions and transitions are its `Model` implementation, and nothing in it changes during a check.

### `Variant` [@ANCHOR: radioctl_models_struct_port_variant]

`models/tx_protocol/src/port.rs`. Which port protocol the loom or exhaustive check runs: `Correct` is the design; `NoBump` has off-senders skip the counter bump; `CheckBeforeLock` checks the counter outside the lock; `OffBypassesLock` sends the off even if the lock is busy; `SnapshotAtDequeue` reads the snapshot when the actor starts instead of at submit. Every broken variant must be caught.

### `Cfg` [@ANCHOR: radioctl_models_struct_protocol_cfg]

`models/tx_protocol/src/protocol.rs`. Bounds and switches of one protocol-model run. `radios`, tick limits `w`, `c`, `hot`, `settle`, `lease_max`, and budgets `keys`, `unkeys`, `relay_kills`, `local_kills`, `deaths`, `selects`, `drops`, `off_fails`, `ext_reported`. `no_epoch_check`, `move_with_lease_out`, `grant_while_moving`, `return_before_off`, `no_hot_delay`, `expiry_without_off`, `snap_at_dequeue`, `arm_after_write`, `off_bypasses_lock`, `die_without_guard`, `no_owner_retry`, `no_lease_expiry`, `untagged_confirm`, `inflight_after_death` and `ext_unreported` each break one rule or open a residual window.

### `Act` [@ANCHOR: radioctl_models_struct_protocol_act]

`models/tx_protocol/src/protocol.rs`. What one radio's actor is doing: `Idle`; `LeaseWait` (asked the switch owner for a lease); `Ready` (granted, not yet in the critical section); `Writing` the PTT-on; `Keyed`; `Unkeying` (sending the PTT-off); and `Dead`, after which only the off layer and the owner act for that radio.

### `Q` [@ANCHOR: radioctl_models_struct_protocol_mailbox_item]

`models/tx_protocol/src/protocol.rs`. One item of an actor's mailbox, taken in order of arrival. `Key` carries `ke`, the relay epoch read when the key was submitted, and `snap`, the local counter when it arrived; `Unkey` asks for a soft unkey; `OffDone` tells the actor that an off-only layer already sent the off.

### `Msg` [@ANCHOR: radioctl_models_struct_protocol_message]

`models/tx_protocol/src/protocol.rs`. A message in flight between relay, worker and switch owner, which may be delivered in any order or dropped. `Key` and `Off` (with epoch `e`, `soft`, and lease `tag`) come from the relay or owner; `Req`, `Grant`, `Deny` carry the lease number `n`; `Return` says whether a PTT-on may have been sent (`used`); `Confirmed` says the requested off is on the wire. `r` is the radio.

### `Rd` [@ANCHOR: radioctl_models_struct_protocol_radio]

`models/tx_protocol/src/protocol.rs`. One radio's state: `relay_epoch`, `act`, request values `ke`, `snap`, `gsnap` (the true snapshot, for judging), lease `nonce`, `mbox`, local counter `lc`, seen epoch `re`, `lock_actor`, watchdog age `wd`, off `job` owed, `confirm` tag, write fields `wr`, `landed`, `stray_write`, `carrier`, `ext` (rig-side keying), `age`, `hot` ticks left, `on_ke` and `on_lc` of the carrier, remaining `keys_left` and `unkeys_left`, and `ofl`, ticks a failed off still occupies.

### `Ls` [@ANCHOR: radioctl_models_struct_protocol_lease_state]

`models/tx_protocol/src/protocol.rs`. The switch owner's lease state for one radio: `Free`; `Granted` with its `age` in ticks and lease number `n`; `Expired` when the maximum age passed and the owner is waiting for an off confirmation; and `Cooling` with the hot-switch ticks still to wait before the lease is released.

### `Mv` [@ANCHOR: radioctl_models_struct_protocol_move]

`models/tx_protocol/src/protocol.rs`. Whether the antenna switch is at rest: `Idle`, `Moving` between positions, or `Settling` with the number of ticks left before it may be used. A carrier that starts while the switch is not `Idle` is a safety violation in the model.

### `Sw` [@ANCHOR: radioctl_models_struct_protocol_switch]

`models/tx_protocol/src/protocol.rs`. The antenna switch and its owner: `pos` the position, `mv` whether it is moving or settling, `ls` one lease state per radio, and `maybe`, one flag per radio set when the rig reported that it may be keyed from its own side (VOX or front panel), which blocks a move.

### `St` [@ANCHOR: radioctl_models_struct_protocol_state]

`models/tx_protocol/src/protocol.rs`. The whole state of the protocol model: `rd` one entry per radio, `sw` the switch and owner, `net` the set of messages in flight, the remaining budgets `selects_left`, `relay_kills_left`, `local_kills_left`, `deaths_left`, `drops_left`, `fails_left`, `ext_left`, `ext_unrep_left`, and `viol`, sticky bits (1 invariant I2 violated, 2 invariant I3).

### `Ev` [@ANCHOR: radioctl_models_struct_protocol_event]

`models/tx_protocol/src/protocol.rs`. One step of the protocol model. Inputs and faults (user key and unkey, relay and local kill, death, message drop, switch select, rig-side keying, failed off), which the deadlock check never takes, and protocol events (deliveries, actor steps, watchdog firing, off sends, owner request, return, confirmation, expiry and retry, switch move and settle, and the clock `Tick`).

### `Proto` [@ANCHOR: radioctl_models_struct_protocol_model]

`models/tx_protocol/src/protocol.rs`. The protocol model itself, the value handed to the Stateright checker and to the recovery pass. Its only field, `cfg`, holds the bounds and the broken-variant switches of the run; its `Model` implementation defines the initial state, the possible events and the transitions.

### `Recovery` [@ANCHOR: radioctl_models_struct_recovery]

`models/tx_protocol/src/protocol.rs`. The result of the recovery (deadlock freedom) pass: `states` is the number of reachable states explored, `stuck` how many of them cannot reach a settled state by protocol events alone, and `example` one such stuck state, or none when there are none. A correct design gives zero.

### `Explored` [@ANCHOR: radioctl_models_struct_explored]

`models/tx_protocol/src/protocol.rs`. What the breadth-first walk returns: the number of states, the protocol edges as (to, from) pairs of state numbers, a flag per state saying whether it is settled, and the state with the requested number if one was asked for. States themselves are not kept, to save memory.
