---
title: bench_fx2_gpio_read
summary: FX2 bench board: Level of every pin PA0..PA7, PB0..PB7 and which are outputs.
see_also: [instruments/fx2/overview, instruments/fx2/limits]
tools: [bench_fx2_gpio_read]
instrument: fx2
tier: read_only
verified: fixtures only
---

# bench_fx2_gpio_read

Reads the pins; changes nothing.

## Arguments

<!-- arguments -->

Returns `levels` (16 numbers, pin 0 first), `outputs` (pin numbers) and `levels_mask`.

## Failure modes

* A board that does not answer: the answer names the cable and reset steps.
* The board is not the bench image: the answer says so and nothing else was sent.

## Example

`{}` returns `{"levels":[0,1,...],"outputs":[]}` (simulated board).
