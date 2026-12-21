---
title: FX2 bench setup
summary: Config entry, the udev rule, the logic levels and what to wire.
see_also: [instruments/fx2/overview, concepts/configuration]
instrument: fx2
verified: fixtures only
---

# FX2 bench setup

```json
{"instruments": {"fx2": {"driver": "fx2", "tier": "read_config", "usb_id": "1209:0001", "serial": "SN-0000", "max_on_ms": 1000, "reserved_pins": [7]}}}
```

* `usb_id`: `vvvv:pppp` of the board once the bench image is loaded; default 1209:0001 (the shared pid.codes test id used for development).
* `serial`: the board's serial number string; needed when two boards match.
* `max_on_ms`: the longest any output stays driven in one call, 1 to 5000, default 1000.
* `reserved_pins`: pins the tools never drive.
* `tier`: `read_config` for reads and capture; `full` to drive pins or write I2C devices.

The board's pins are 3.3 V logic, tolerate 5 V on inputs, and drive only a few milliamps: wire a series resistor (a few hundred ohms) in every output and use a buffer for anything heavier. The I2C lines need pull-ups. The tools never connect to anything the owner has not wired. Give the bench user access to the USB device with a udev rule of the owner's own (the standing rules say the agent shows the exact text first); nothing is installed by the driver.
