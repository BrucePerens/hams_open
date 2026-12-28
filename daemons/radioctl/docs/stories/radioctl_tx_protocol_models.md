# radioctl transmit-protocol models

Function anchors for the standalone model-checking crate `models/tx_protocol`, which proves the transmit protocol in `docs/manual/17-transmit-protocol.md`. The crate holds a loom model of the port critical section and a stateright model of the whole protocol. It has no production code and keys nothing. Re-run with the command in manual section 17.6.

## `src/port.rs`

### `check_bounded(variant, offs, bound)` [@ANCHOR: radioctl:radioctl_models_check_bounded]

Runs the loom model of one PTT-on writer and `offs` off senders for one lock variant, with an optional preemption bound, and returns the number of interleavings explored. Panics on the first interleaving where a PTT-on follows the last PTT-off (invariant I1). With `None` the search is exhaustive.

### `check_later_key_may_key()` [@ANCHOR: radioctl:radioctl_models_check_later_key_may_key]

Loom check that a key request submitted after an off request is allowed to key: an off request must not block the later key for good.

## `src/protocol.rs`

### `Proto::init_states` [@ANCHOR: radioctl:radioctl_models_init_states]

The start state of the stateright model: every radio idle, every lease slot free, no carrier, no budget spent.

### `Proto::actions` [@ANCHOR: radioctl:radioctl_models_actions]

Lists every event that may happen in a state: client requests, actor steps, owner steps, faults within the budgets, and time ticks. A tick is allowed only when nothing urgent is pending (see `tick_allowed`).

### `Proto::next_state` [@ANCHOR: radioctl:radioctl_models_next_state]

Applies one event and returns the new state, or none if the event has no effect. The broken variants of `Cfg` change this function, and nothing else, to show that each rule is needed.

### `Proto::tick_allowed` [@ANCHOR: radioctl:radioctl_models_tick_allowed]

Says whether a time tick may pass. A tick is refused while an urgent step is waiting, so the model cannot hide a race by letting time jump over it.

### `i1_ok` [@ANCHOR: radioctl:radioctl_models_i1_ok]

The I1 check on one state: no PTT-on was sent after an off request that has no later PTT-off. Judged on what was asked, using ghost fields, not on the actor's own view.

### `recovery(model)` [@ANCHOR: radioctl:radioctl_models_recovery]

Deadlock freedom (invariant R). Builds the whole reachable graph and, by reverse reachability, counts the states that cannot reach a settled state by protocol events alone. The design gives 0 stuck states; the variants without owner retry or lease expiry give stuck states and an example.

### `explore(model, want)` [@ANCHOR: radioctl:radioctl_models_explore]

The walk under `recovery`: visits every reachable state breadth first and returns the state count, the protocol edges, which states are settled, and the state numbered `want`. It keeps a 128-bit fingerprint per state rather than the state, so the ten-million-state SO2R graph needs about 1.5 GB instead of 6 GB.

## `src/keying.rs`

The relay's keying layer beside the protocol (manual section 17.6.7): the `TxHolds` table, SDR grants and the exclusive claim, the antenna lease across a failed PTT-off, and the rotator Stop. `Cfg::current()` is the code on main, `Cfg::fixed()` the key-token design.

### `Keying::init_states` [@ANCHOR: radioctl:radioctl_models_keying_init_states]

The start state: no carrier, the SDR radio in shared receive, the rotator idle; a part whose budget is 0 starts in its finished state, so it adds no states.

### `Keying::actions` [@ANCHOR: radioctl:radioctl_models_keying_actions]

Lists every step that may happen: the CAT hold's claim, key-on, confirm and release and the other source's key and unkey; the lease keying and its off (failing within the budget); the SDR starts, ends, revokes, late hold releases and the pump guards in their field order; the rotator goto and Stop.

### `Keying::next_state` [@ANCHOR: radioctl:radioctl_models_keying_next_state]

Applies one step. Each `Cfg` fix switch changes only this function (and the start mutex changes `actions`), and sets the sticky property bit at the step where main's rule cuts another transmission's carrier, moves the switch under a carrier or writes a move after a Stop.

### `Keying::sink_unkey` [@ANCHOR: radioctl:radioctl_models_keying_sink_unkey]

The SDR sink is unkeyed on behalf of one start (or the arbiter for a safety revoke). If the sink was raised by another start's grant that is still pumping and was not revoked, that transmission has been cut: the S1 bit is set.

### `Keying::handle_unkey` [@ANCHOR: radioctl:radioctl_models_keying_handle_unkey]

`SdrKeyHandle::unkey` of one start: its grant becomes invalid; on main it always unkeys the shared sink, with `grant_scoped_unkey` only when it flipped its own grant from valid to invalid.

### `Keying::end_active` [@ANCHOR: radioctl:radioctl_models_keying_end_active]

The arbiter's `end_active`: revokes whatever grant is active and unkeys the sink if that grant raised it, on behalf of the start that asked.

### `Keying::give_back` [@ANCHOR: radioctl:radioctl_models_keying_give_back]

A start gives back the exclusive claim: on main `release_exclusive` by owner (ends any active grant); with `unclaim_by_claim` only if the claim is still this start's own, ending only its own grant.
