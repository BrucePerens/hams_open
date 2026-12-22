# FX2LP bench instrument: wire protocol 0.2, device type 0x0002

This license applies only to the documentation herein. Since 17 USC 102(b) limits the scope of copyright, and schematics can not be copyrighted, this license does not limit in any way the construction of an actual hardware device. The licence is AGPL-3.0-or-later.

Status: DEFINITION. No firmware implements this yet; the host driver (`daemons/bench_mcp/src/fx2/`) and its simulator follow
it exactly. Licence: AGPL-3.0-or-later.

All requests are vendor requests (bmRequestType vendor, device) on endpoint zero, at most 64 data bytes, all integers little
endian. 0xA0..0xAF are Cypress's and never used. A request the firmware refuses (bad argument, wrong order, a pin it may not
drive) STALLs; a STALL is a refusal, not a link error. Pin ids: 0..7 = PA0..PA7, 8..15 = PB0..PB7. Only PA pins can be outputs.

## Safety rules (enforced by the firmware, the host only asks)

* Every pin is an input at power-up, after USB bus reset and suspend, and when the host is lost.
* An output exists only after `PIN_CONFIG` with a non-zero maximum on-time; the firmware drives the pin to its idle level
  at most that long (the hardware timer, not the host, ends it) and then releases it to input.
* Heartbeat: any request counts. If none arrives for the GET_INFO heartbeat lapse (default 2000 ms) every output is released.
* The bench image has no function map, no PTT or keyline roles and no transmit-path function. The relay refuses this device
  type (hams_open PR 1408) and bench_mcp refuses the station type 0x0001.

## Requests

| Req | Dir | wValue | wIndex | Data | Meaning |
|---|---|---|---|---|---|
| 0x01 GET_INFO | IN | 0 | 0 | record | Same record as the station image (`../fx2_station_io/README.md`): length, protocol major 0 / minor 2, device type **0x0002**, firmware, board, capability flags, safe-state kind 0 (all released), default max on-time ms, heartbeat lapse ms, ports exposed, port A pins the firmware may drive, endpoint count. Capability flags: 0x08 hw_timeout, 0x10 heartbeat, 0x20 safe_on_reset (all three required), 0x100 i2c, 0x200 spi, 0x400 capture, 0x800 pulse, 0x1000 frequency, 0x2000 self_test |
| 0x30 PIN_CONFIG | OUT | pin | bit0: 1 output, 0 release to input | u16 max on-time ms (output only) | Stalls for a non-drivable pin or on-time 0 |
| 0x31 PIN_SET | OUT | pin | level 0/1 | - | Stalls unless the pin is a configured output |
| 0x32 PIN_GET | IN | 0 | 0 | 4 bytes | output-enable mask (u16), level of every pin (u16) |
| 0x33 RELEASE_ALL | OUT | 0 | 0 | - | Every output to input |
| 0x40 I2C_SPEED | OUT | 0 | 0 = 100 kHz, 1 = 400 kHz | - | |
| 0x41 I2C_WRITE | OUT | 7-bit address | bit0: no stop (a repeated start follows) | 0..32 bytes | Stalls on no acknowledge; empty data is the scan probe |
| 0x42 I2C_READ | IN | address, count << 8 | 0 | count bytes | 1..32 bytes; stalls on no acknowledge |
| 0x50 SPI_CONFIG | OUT | 0 | 0 | sck, mosi, miso, cs, mode, half period us (u16) | sck/mosi/cs must be configured outputs; chip select active low |
| 0x51 SPI_XFER | OUT | 0 | 0 | 1..32 bytes | MSB first; the answer is read with 0x52 |
| 0x52 SPI_RESULT | IN | 0 | 0 | the clocked-in bytes | |
| 0x60 CAPTURE_START | OUT | 0 | 0 | rate code, samples (u16), trigger mask, trigger value | Rate codes: 0..7 = 10 k, 100 k, 500 k, 1 M, 2 M, 5 M, 12 M, 24 M samples/s of PB0..PB7; up to 4096 samples |
| 0x61 CAPTURE_STATUS | IN | 0 | 0 | done (u8), samples captured (u16) | |
| 0x62 CAPTURE_READ | IN | offset | 0 | up to 64 bytes | One byte per sample, bit n = PBn |
| 0x70 PULSE | OUT | 0 | 0 | pin, active level, width us (u32), gap us (u32), count (u16) | Stalls unless the pin is a configured output and width <= its max on-time |
| 0x71 PULSE_STATUS | IN | 0 | 0 | busy (u8) | |
| 0x80 FREQ_START | OUT | 0 | 0 | pin, gate ms (u16) | Counts rising edges on any pin |
| 0x81 FREQ_RESULT | IN | 0 | 0 | edges (u32) | After the gate has elapsed |
| 0x90 SELF_TEST | IN | 0 | 0 | failed mask (u8) | bit0 RAM, bit1 timers, bit2 port logic, bit3 I2C controller |

## Not defined yet

The two UARTs as a TTL serial bridge, edge timing between two pins, and the bulk-endpoint GPIF stream for captures above 4096
samples. The firmware image (to be built on `../fx2_station_io/core`) and a hardware test with a logic analyzer are the
owner's, once a board is on the bench.
