# 11. Testing

Tests in this repository follow the standing rule: they use the production code paths, with no
test-only features. A virtual rig is the same engine-and-actor path as a real one with a different
transport. Rust is tested on the development machine, not in CI (AGENTS.md); record what you ran in the
commit or pull request.

## Running everything

From `daemons/radioctl`, under `nice`, with a target directory of your own that you delete when the job
is done (never a per-worktree `target/`, and do not share one between jobs building at the same time):

```sh
export CARGO_TARGET_DIR=$HOME/.cache/hams-cargo-target-mywork
nice -n 10 cargo fmt --check
nice -n 10 cargo clippy --all-targets --all-features -- -D warnings
nice -n 10 cargo test --all-features --no-fail-fast
rm -rf "$CARGO_TARGET_DIR"
```

`--all-features` turns on the `hamlib-oracle` tests, which need Hamlib's `rigctld` and `rigctl` binaries
(Hamlib 4.6.2 is installed on the development machine); without the binaries they fail loudly rather than
skip. Without the feature the rest runs on a machine with no Hamlib. The workspace lints (`missing_docs`
as a warning, `unwrap`, `expect`, `panic` and `unsafe` denied) apply to tests and examples too; test files
that must use `expect` say so with an `allow` at the top.

## Layers of test

| Layer | Where | What it proves |
|---|---|---|
| Unit tests | next to the code | encoders, decoders, name tables, the schedule and cache logic |
| Virtual rigs | `radioctl-protocols/src/virtual_rig.rs`, `io.rs` | an engine and a simulated radio generated from the same description agree on every operation |
| Transcript replay | `rigs/transcripts/`, `tests/integration/rig_files.rs`, `conformance::replay` | a description, its engine and its virtual rig agree on the bytes of a recorded or hand-written session |
| FlexRadio over TCP | `radioctl-protocols/tests/integration/flex_actor.rs` | the Flex engine, the actor and the TCP transport against a virtual radio on a loopback listener; no keying line reaches the wire while the gate is closed |
| The actor | `radioctl-core/tests/integration/actor.rs` | priorities, deadlines, preemption, the cache, polling, the event stream, the fail-closed unkeys and the transmit watchdog, two runtimes; time is paused with `start_paused` so the tests are fast and deterministic |
| Transports | `radioctl-core/tests/integration/transports.rs` | real pseudo-terminals, a vanished and reopened port, control lines, TCP, a fake sysfs tree |
| OpenHPSDR over a loopback emulator | `radioctl-protocols/tests/integration/hpsdr_actor.rs` | the HPSDR engine, the bridge and the actor against the `hpsdr` crate's Protocol 1 and 2 emulators |
| Transmit frequency | `radioctl-protocols/tests/integration/tx_frequency.rs` | on virtual Kenwood, Elecraft, Yaesu newcat and CI-V radios in split, `active_tx_frequency` equals the transmit VFO's frequency and the callback reports it |
| The splitter | `radioctl-splitter/tests/splitter.rs` | shared reads, CI-V echo, unsolicited frames, PTT ownership, real ptys, TCP clients |
| radioctld | `radioctld/tests/*.rs` | recorded protocol transcripts, several clients, arbitration, the closed gate leaving no byte on the transport, the bounds |
| Property tests | `radioctl-protocols/tests/integration/robustness.rs`, `radioctld/tests/integration/parser_props.rs` | no byte sequence panics a parser; chunking does not change what a parser finds; whole-pipeline lines never transmit through a closed gate |
| Hamlib oracle | `radioctl-protocols/tests/integration/rigctld_oracle.rs`, `radioctld/tests/integration/rigctl_oracle.rs` | agreement with Hamlib 4.6.2 (below) |
| Conventions | `radioctl-core/tests/integration/conventions.rs` | SPDX headers, AGPL manifests, anchor parity |
| This manual | `radioctld/tests/integration/manual.rs` | the pages match the code and the examples run |

## Virtual rigs

`VirtualRig::from_description` builds a simulated radio of a description's family. It owns all its state,
shares nothing (any number run at once), and is sans-IO: `feed(bytes, now)` returns what the radio would
answer. `io::spawn_virtual_rig` runs one behind an in-memory duplex stream with an optional reply delay and
returns a `VirtualRigControl` to read its state, turn its knobs (`front_panel(PanelChange::...)`) and
change its speed. `radioctld`'s `virtual` transport uses the same function.

Virtual rigs implement what the engines use plus a few fixed answers that Hamlib's backends request at
start-up (so the oracle can run). They are **not** models of radios: a few starting values (levels,
firmware, SWR) are our own choices.

The raw CI-V meters are checked against Hamlib in two halves that share literals: the Hamlib oracle
batch (`rigctld_oracle.rs`, `hamlib_converts_the_virtual_ic7300s_keyed_meters_...`) keys the virtual
IC-7300 and asserts the floats Hamlib's own `rigctld -m 3073` answers for `SWR`, `ALC`,
`COMP_METER`, `VD_METER` and `ID_METER` (deflections 12, 80, 0, 130, 90); `radioctld`'s
`tests/integration/meters.rs` asserts the same numbers from `radioctld` through its `rigctl` protocol. They agree
because both use the same published scale points, which says nothing about a real radio: the
points stay unverified until a bench measurement.

`Daemon::stop` stops every task the daemon started, including the listener of a virtual rotator
(`VirtualRotatorControl::stop`); `radioctld`'s `tests/integration/rotator.rs` checks the port is closed after it.
`ProtocolEngine::open_requests` and `link_restored` are tested with the virtual rigs and their fault
knobs (drop the link, reconnect, check the set-up frames precede traffic and that none transmits;
chapter [3](03-architecture.md)).

## Transcript replay

See chapter [6](06-rig-descriptions.md). `cargo test -p radioctl-protocols --test integration rig_files::` loads every
description and replays every transcript. The recorded sessions of `radioctld`
(`crates/radioctld/tests/transcripts/*.txt`) are text files of `>` client lines and `<` server lines
replayed against a daemon over TCP.

## The Hamlib oracle

Hamlib is used as an independent implementation to compare with; its binaries are invoked and nothing
is copied.

- **Engine against `rigctld`** (`radioctl-protocols`, feature `hamlib-oracle`). Each radio's virtual twin is
  driven twice with the same scenario: once through Hamlib's `rigctld`, started on a pty whose master is the
  virtual rig, and once through radioctl's engine. The readings and final states are compared and the
  bytes Hamlib sent are printed (`--nocapture`). Disagreements that have been looked at are listed in
  `known_*_divergences` functions with the step; a new disagreement fails the test.
- **`radioctld` against `rigctl`** (`radioctld`, feature `hamlib-oracle`). Hamlib's own client, `rigctl -m 2`,
  drives `radioctld` over TCP against a virtual KX3, IC-7300 and TS-590SG, reads back the capabilities the
  daemon advertises in `\dump_state`, is refused while the gate is closed, keys only when the configuration
  opened the gate, and works in VFO mode.

```sh
nice -n 10 cargo test -p radioctl-protocols --features hamlib-oracle --test integration rigctld_oracle:: -- --nocapture
nice -n 10 cargo test -p radioctld --features hamlib-oracle
```

Set `RIGCTLD=/path` or `RIGCTL=/path` if the binaries are not on the `PATH`.

**How the harness waits.** Hamlib 4.6.2's `rigctld` opens the rig before it answers any client, so
there is no readiness handshake to wait for: a model it cannot open either drops the client (a
connection reset) or retries the open forever without answering. Both end as the `NoAnswer` steps the
`known_*_divergences` lists already record. When `rigctld` is late with an answer, the harness waits one
more answer timeout for the same answer and does not resend the command (`rigctld` queues a client's
commands in order, so a late answer to the first would be read as the answer to the second, and every
later step one late); the wait is counted and printed. A reset or closed connection is never waited on.
The engine suite last passed with 28 tests in 187 seconds when the harness was changed this way
(hams_open #1218), with the divergence lists unchanged. Recorded disagreements at that time: the TS-590 and TS-590SG VFO B frequency
and AF gain; the IC-7610's split flow and VFO B; the IC-9700's VFO B; the Xiegu X108G's final VFO A; for the legacy Yaesu files, Hamlib's reads of frequency and mode fail against the virtual radio (its writes agree, and its FT-817 backend is not run because it sends an EEPROM read no manual documents). The Yaesu newcat files have none. The Flex files are not run through the oracle at all. Each is an open question for a bench check, not a verdict.

## Property tests and fuzzing

Coverage-guided fuzzing is `daemons/radioctl/fuzz/` (cargo-fuzz, libFuzzer), **outside the workspace**
(its own `[workspace]` table), so `cargo build --workspace`, `cargo test --workspace` and CI never compile
it. It needs a nightly compiler new enough for the workspace (`rust-version` 1.98 or later; a dated one
such as `nightly-2026-10-25` installed with `rustup toolchain install nightly-2026-10-25 --profile
minimal`, which leaves the default toolchain alone). Targets: `civ_frames` (CI-V frame parser and engine: buffer bounded under garbage and endless `FE`, resync on a good frame; 155 thousand runs in 9 minutes, 2026-12-09, no crash), `kenwood_tokens` (the `;` tokenizer and the Kenwood, Yaesu and Elecraft engines, same properties; 124 thousand runs, no crash), `legacy_pcr_bytes` (Yaesu legacy blocks and Icom PCR lines; 477 thousand runs, no crash), `all_engines_ops` (every shipped rig's engine driven with a sequence of every op kind, reads and sets, each followed by an arbitrary reply; 1.2 million runs in 4 minutes, 2026-12-07, no crash), `all_engines_reply` (every shipped rig's engine through `engine_for`, after a read request; 9.8 million runs in 10 minutes, 2026-12-06, no crash), `engine_feed` (the Icom, Kenwood, Elecraft,
Yaesu newcat and legacy, Flex and HPSDR engines and the virtual rigs), `flex_lines`, `scope_frames`,
`rigfile_parse`, `radioctld_lines`, `hpsdr_packets` and `splitter_personalities`. Run one with
`cd daemons/radioctl/fuzz && cargo +nightly-2026-10-25 fuzz run -s none <target> -- -max_total_time=60`
(`-s none`: the code forbids `unsafe`, so the address sanitizer adds nothing; overflow checks stay on).
The first 60-second run of each target (2026-11-01, 0.6 to 6 million executions) found nothing; the corpora
and artifacts are not committed. The `proptest` tests that stand beside them are: arbitrary byte sequences of up to 600 bytes through each engine and the
virtual rigs, arbitrary text through the description and transcript parsers, arbitrary lines through the
`radioctld` parser, and a whole-pipeline run that must never transmit through a closed gate. The proposal
asks for fuzzing of every parser; longer runs (hours) and a corpus kept between sessions are not done.

## The anchor convention (ADR 0090)

hams.com ADR 0090 requires every function
to have a test anchor. In this crate:

- A non-test function carries a comment line immediately above it with the anchor marker and a unique
  id. The ids here look like `radioctl_core_rig_spawn`: the crate, then the thing.
- Its test carries a comment with the same id and the word `Tests` before the marker.
- `README.md` documents the id in its function reference, written with the prefix `radioctl:`.
- `crates/radioctl-core/tests/integration/conventions.rs` fails when source, tests and README disagree, and when a Rust
  file lacks its SPDX header. `hams_shared/tools/check_rust_function_test_anchors.py` is the repository
  ratchet; it does not scan `examples/`, `tests/`, `benches/`, `fuzz/` or `build.rs`, which is why the
  examples and this manual's test carry no anchors.
- When you add a function, add its marker, its test and its README line in the same change. When you move
  logic, move the anchor with it. Never remove an anchor to quiet a linter. This manual avoids writing the marker
  in its text so that the anchor scanner does not read it as a reference.

## Before you merge

Follow AGENTS.md. In short: work in a worktree under `~/workspace/tmp` made with `git worktree add -b` from
the `hams_open` checkout and run `python3 fix_worktree_symlinks.py` in it (again after any rebase); fetch and
rebase often because other agents edit these crates; run the commands above; then, from the worktree root with
the work committed:

```sh
HAMS_COM_TREE=$HOME/workspace/hams_com nice -n 10 python3 hams_shared/tools/run_linters.py --changed
nice -n 10 python3 hams_shared/tools/run_linters.py --only verify_anchors
nice -n 10 python3 hams_shared/tools/run_linters.py --only check_rust_function_test_anchors
nice -n 10 python3 hams_shared/tools/run_linters.py --only check_cargo_clippy
nice -n 10 python3 hams_shared/tools/run_linters.py --only check_cargo_fmt
```

Merge by pull request (`devbox_tools/prmerge.sh`), put the test results in the PR text, and remove the
worktree and branch at once after the merge.

## Fault injection on the virtual rig

`spawn_virtual_rig` (radioctl-protocols `io.rs`) runs a virtual rig behind an in-memory stream, and its
`VirtualRigControl` carries the knobs the timing-policy tests turn: `set_reply_delay` (a slow radio),
`set_reply_jitter` (an uneven one, from a seeded generator so a run is repeatable), `set_echo` (the
controller's own bytes come back first, as on a single-wire CI-V bus), `set_reply_chunk` (an answer
arrives in pieces across several reads), `truncate_replies` (an answer loses its last byte: a frame that
never ends) and `drop_replies` (an answer is lost altogether). `front_panel` while an answer is pending
interleaves a transceive frame with it. The tests at the end of `crates/radioctl-core/tests/integration/actor.rs` pin
what the actor does under each: jitter inside the timeout costs nothing, an echo is neither junk nor a
report, a split answer is one answer, a cut frame is a timeout and a clean retry, a silent radio fails
within `timeout × (1 + retries)` with one frame per attempt, and a knob turned during a read is an event
of its own. None of this keys anything.
