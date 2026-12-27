# Firmware plan

This license applies only to the documentation herein. Since 17 USC 102(b) limits the scope of copyright, and schematics can not be copyrighted, this license does not limit in any way the construction of an actual hardware device.

SPDX-License-Identifier: AGPL-3.0-or-later

Not written. Pico SDK and TinyUSB (both permissive licences); our code AGPL-3.0-or-later.

1. **USB composite device:** audio stereo in and out, 24-bit at 48 and 96 kHz, asynchronous with a feedback
   endpoint (the codec's oscillator is the clock master); one CDC-ACM port (CAT later; PTT on DTR=1 with RTS=0,
   the AIOC convention); CM108-style HID PTT; a vendor interface with `GET_INFO` (protocol version, sub-ID "rig
   interface", versions, capabilities, endpoint roles, safe state, time-out and heartbeat flags), as in
   `hams_com/docs/proposals/HAMS_USB_DEVICE_PROTOCOL.md`. TinyUSB's UAC2 support first, UAC1 if an operating system
   needs it (unverified). The sub-ID number is assigned in `hardware/USB_DEVICE_TYPES.md`. Use the 0x1209:0x7373
   identifier only as that document and the pid.codes registration allow.
2. **I2S:** PIO slave on GP10 to GP13, DMA both ways.
3. **Codec start:** raise RST with the clock running; write register 72 (master, 512 fs for 48 kHz, 256 fs for
   96 kHz), register 67 CSEL2=1 (DAC uses BCK1/LRCK1), then register 64 = 0xC1 (leave power save, single-ended out).
4. **PTT engine:** shared with the FX2 station image (`hardware/fx2_station_io/core/`; port its logic and tests,
   not its hardware access). Maximum on-time (default 180 s), minimum off time, release on USB reset, suspend or
   disconnect, heartbeat lapse release for relay sessions, a status word with the release reason, hardware watchdog.
   GP15 is low at boot and in every fault path.
