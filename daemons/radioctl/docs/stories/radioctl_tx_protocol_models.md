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
