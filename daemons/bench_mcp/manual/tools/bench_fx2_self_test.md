---
title: bench_fx2_self_test
summary: FX2 bench board: The board's own self test with nothing wired.
see_also: [instruments/fx2/overview, instruments/fx2/limits]
tools: [bench_fx2_self_test]
instrument: fx2
tier: read_config
verified: fixtures only
---

# bench_fx2_self_test

Asks the board to check its RAM, timers, port logic and I2C controller. Drives no pin. The result is the board's report, not a judgement of the bench.

## Arguments

<!-- arguments -->

Returns `failed_mask` and `checks` (name and failed for each).

## Failure modes

* A set bit: reset the board (`bench_usb_reset`) and repeat; if it stays set the board is faulty.
* The board is not the bench image: the answer says so and nothing else was sent.

## Example

`{}` returns `{"failed_mask":0,...}` (simulated board).
