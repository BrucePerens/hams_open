---
title: USB-Blaster troubleshooting
summary: Errors from the cable and the chain scan and what to do.
see_also: [instruments/usb_blaster/setup, tools/bench_jtag_scan]
instrument: usb_blaster
verified: measured on the dev box 2026-11-29 (cable detected and a read-only chain scan answered with one Altera device, IDCODE 0x028230dd, identified as Cyclone IV GX EP4CGX30 from the OpenOCD cyclone-iv.cfg table (not in openFPGALoader's list); 2026-11-23 the same scan had TDO stuck at 0 with the board unpowered); everything else fixtures only
---

# USB-Blaster troubleshooting

* `Access denied (insufficient permissions)` or no cable listed: the user cannot open the USB device; see [setup](instruments/usb_blaster/setup).
* `JTAG init failed with: TDO is stuck at 0` (seen on the dev box, 2026-11-23): the cable answers but nothing drives TDO. The target board is unpowered, the JTAG header is not connected, or the cable is plugged into the wrong header.
* `cannot start openFPGALoader`: install it or set `program`.
* A load fails half way: the SRAM design is undefined; power-cycle the board. A failed flash write may leave the flash half written: retry the same write or recover over JTAG with the original image; do not power-cycle before that.
