---
title: bench_fx2_gpio_write
summary: FX2 bench board: Drives one output pin to a level for at most max_on_ms, then releases all outputs and verifies.
see_also: [instruments/fx2/overview, instruments/fx2/limits]
tools: [bench_fx2_gpio_write]
instrument: fx2
tier: full
verified: fixtures only
---

# bench_fx2_gpio_write

DRIVES a pin (3.3 V logic, a few mA, put a series resistor in the wiring). The pin is declared with its maximum on-time before it is driven; the tool reads the pins every 100 ms while it holds (this keeps the board's heartbeat), then releases every output and checks that none is enabled. `dry_run` returns the plan and sends nothing.

## Arguments

<!-- arguments -->

Returns `readback_levels` (the pin as read during the hold), `outputs` and `verified_released`.

## Failure modes

* `hold_ms` above the config's max_on_ms, a reserved pin or a pin the board does not report as drivable is refused before any request. If release cannot be confirmed the error says SAFE STATE NOT CONFIRMED and tells you to unplug the board; run `bench_fx2_safe_state`.
* The board is not the bench image: the answer says so and nothing else was sent.

## Example

`{"pin":2,"level":true,"hold_ms":100}` returns `{"verified_released":true,...}` (simulated board).
