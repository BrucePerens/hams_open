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
