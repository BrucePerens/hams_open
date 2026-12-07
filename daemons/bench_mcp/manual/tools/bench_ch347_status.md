---
title: bench_ch347_status
summary: CH347 adapter: the mode from the USB product id, the serial ports, and per function either available or the operator instruction (DIP switch positions, replug).
see_also: [instruments/ch347/overview, instruments/ch347/operation]
tools: [bench_ch347_status]
instrument: ch347
tier: read_only
verified: measured on the unit (Waveshare USB TO UART/I2C/SPI/JTAG board, CH347T, switches in M0, bcdDevice 4.41), 2026-12-04
---

# bench_ch347_status

Reads the USB tree (sysfs); sends nothing to the adapter. Run it after every replug: it detects afresh each call.

## Arguments

<!-- arguments -->

`need` (optional) names the function you are about to use; the device entry then has `need: {function, ready, operator_instruction}`.

## Returns

Per device: `usb_path`, `vid_pid` (`1a86:55da`), `mode` (`M0`..`M3`, `CH347F`), `mode_summary`, `dip_switch` (the positions that select this mode), `uart_ports` (`port`, `header` UART0 or UART1, `device`, `usable_by_this_user`), and `functions` (`uart`, `uart_second_port`, `i2c_spi`, `jtag`), each `available: true` or `available: false` with an `operator_instruction` that says which DIP switch positions to set, to unplug and replug, and to call this tool again.

## Failure modes

* No adapter on the bus: the error tells the operator to plug it in and lists the switch positions.

## Example

`bench_ch347_status {"need":"i2c"}` in mode M0 returns `ready: false` and `operator_instruction: "Ask the operator to unplug the adapter's USB cable, set the red DIP switch to mode M1 (switch 1 OFF, switch 2 ON; USB 1a86:55db, ...), and plug the cable back in ..."`.

## What was measured

On the unit with both switches OFF: `vid_pid` 1a86:55da, mode M0, two ports (`/dev/ttyACM0` UART0, `/dev/ttyACM1` UART1) usable by the bench user. The M1 to M3 answers come from the fake tree; the switch was not moved.
