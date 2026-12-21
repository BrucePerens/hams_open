---
title: bench_fx2_info
summary: FX2 bench board: Identity of the bench FX2 from GET_INFO and the owner's limits; refuses a non-bench board.
see_also: [instruments/fx2/overview, instruments/fx2/limits]
tools: [bench_fx2_info]
instrument: fx2
tier: read_only
verified: fixtures only
---

# bench_fx2_info

Sends GET_INFO and nothing else. Refuses the relay's station image (device type 0x0001) and any unknown type before another request.

## Arguments

<!-- arguments -->

Returns `protocol`, `device_type`, `firmware`, `capabilities`, `drivable_pins`, `default_max_on_ms`, `heartbeat_ms` and the config `limits`.

## Failure modes

* Not the bench type: load the bench image (`hardware/fx2_bench`) or fix the `usb_id` in the config. No device found: cable, udev rule.
* The board is not the bench image: the answer says so and nothing else was sent.

## Example

`{}` returns `{"protocol":"0.2","device_type":2,...}` (simulated board).
