---
title: FX2LP bench instrument (device type 0x0002)
summary: The Cypress CY7C68013A (FX2LP) board as a bench tool: pin I/O, I2C, SPI, logic capture, pulses, frequency counting and a self test, over vendor USB control requests.
see_also: [instruments/fx2/overview, instruments/fx2/setup, instruments/fx2/limits]
instrument: fx2
verified: fixtures only
---

# FX2LP bench instrument (device type 0x0002)

`"driver": "fx2"`: an inexpensive FX2LP board running the bench firmware image, the second of the two FX2 device types of the hams USB device family (the first, the station I/O image, belongs to the relay and is refused here). The firmware image itself is not written yet: the driver and the tools are built and tested against a simulated board that follows `hardware/fx2_bench/PROTOCOL.md`, and nothing here has run on a real board. Start with [overview](instruments/fx2/overview).

<!-- children -->
