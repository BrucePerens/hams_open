---
title: FX2 bench limits
summary: Ranges, where each comes from, and what is not built or not verified.
see_also: [instruments/fx2/setup]
instrument: fx2
verified: fixtures only
---

# FX2 bench limits

* Output pins: PA0..PA7 only (pins 0 to 7), minus the config's `reserved_pins` and what GET_INFO does not report as drivable. On-time: at most `max_on_ms` (config, at most 5000). A pulse is at most `max_on_ms` times 1000 microseconds; a train at most 10 s.
* I2C and SPI: at most 32 data bytes per call (the board's buffer); I2C 100 or 400 kHz; SPI half period 1 to 1000 microseconds.
* Capture: PB0..PB7, 4096 samples, eight rates from 10 kHz to 24 MHz (the highest rates depend on the GPIF and are not verified).
* Frequency: gates 10 ms to 2 s; reliable below 100 kHz (design figure, polled input).
* Levels: 3.3 V, a few mA per pin, 5 V tolerant inputs (chip data sheet, to be confirmed against the board).
* No transmit-path function exists in the image. Legal compliance of anything wired to a radio is the owner's responsibility.

Not built: the firmware image, the TTL serial bridge on the two UARTs, edge timing between two pins, a capture saved as a file. Nothing in this module has run on a real board: every page says `fixtures only`.
