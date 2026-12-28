---
title: bench_fx2_capture
summary: FX2 bench board: Logic capture of PB0..PB7 at a chosen rate, with an optional trigger.
see_also: [instruments/fx2/overview, instruments/fx2/limits]
tools: [bench_fx2_capture]
instrument: fx2
tier: read_config
verified: fixtures only
---

# bench_fx2_capture

Starts a capture into the board's 4096-sample buffer, waits up to 2 s, and fetches the samples in 64-byte chunks. Inputs only: it drives nothing.

## Arguments

<!-- arguments -->

Returns `rate_hz`, `samples`, `duration_s`, `changes_per_channel` (eight numbers) and `samples_hex` (one byte per sample, bit n = PBn).

## Failure modes

* A rate not in the list is refused with the list. No trigger within 2 s: capture again without a trigger and check the signal.
* The board is not the bench image: the answer says so and nothing else was sent.

## Example

`{"samples":100,"rate_hz":2000000}` returns `{"samples":100,"changes_per_channel":[99,0,...]}` (simulated board).
