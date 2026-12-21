---
title: bench_fx2_frequency
summary: FX2 bench board: Frequency counter: counts rising edges on one input pin over a gate time.
see_also: [instruments/fx2/overview, instruments/fx2/limits]
tools: [bench_fx2_frequency]
instrument: fx2
tier: read_only
verified: fixtures only
---

# bench_fx2_frequency

Counts for `gate_ms` and returns the edges. The firmware polls the pin, so only below 100 kHz (design figure, not measured).

## Arguments

<!-- arguments -->

Returns `edges`, `frequency_hz` and `above_design_limit`.

## Failure modes

* `above_design_limit` true: the number is a lower bound, not a measurement.
* The board is not the bench image: the answer says so and nothing else was sent.

## Example

`{"pin":9,"gate_ms":40}` returns `{"edges":500,"frequency_hz":12500.0}` (simulated board).
