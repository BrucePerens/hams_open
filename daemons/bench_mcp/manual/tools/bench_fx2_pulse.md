---
title: bench_fx2_pulse
summary: FX2 bench board: Pulse train on one output pin, timed by the board's timers (keying patterns, PTT lead and lag).
see_also: [instruments/fx2/overview, instruments/fx2/limits]
tools: [bench_fx2_pulse]
instrument: fx2
tier: full
verified: fixtures only
---

# bench_fx2_pulse

DRIVES a pin. Each pulse is at most max_on_ms times 1000 microseconds, the whole train at most 10 s. The pin is released and verified afterwards. `dry_run` returns the plan and sends nothing.

## Arguments

<!-- arguments -->

Returns `pin`, `pulses`, `width_us`, `gap_us`, `train_us` and `verified_released`.

## Failure modes

* Over-long pulses, reserved or undrivable pins and long trains are refused before any request.
* The board is not the bench image: the answer says so and nothing else was sent.

## Example

`{"pin":3,"width_us":500,"gap_us":1500,"count":10}` returns `{"train_us":20000,"verified_released":true}` (simulated board).
