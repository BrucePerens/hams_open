---
title: bench_fx2_safe_state
summary: FX2 bench board: Releases every output to input and verifies it.
see_also: [instruments/fx2/overview, instruments/fx2/limits]
tools: [bench_fx2_safe_state]
instrument: fx2
tier: read_config
verified: fixtures only
---

# bench_fx2_safe_state

Sends RELEASE_ALL and reads the pin state back. Safe at any time.

## Arguments

<!-- arguments -->

Returns `outputs` and `verified`.

## Failure modes

* If an output is still enabled the error says SAFE STATE NOT CONFIRMED and tells you to unplug the board.
* The board is not the bench image: the answer says so and nothing else was sent.

## Example

`{}` returns `{"outputs":"released","verified":true}` (simulated board).
