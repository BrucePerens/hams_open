---
title: FX2 bench protocol notes
summary: Where the protocol comes from and which facts are confirmed.
see_also: [instruments/fx2/limits, concepts/extending/provenance]
instrument: fx2
verified: fixtures only
---

# FX2 bench protocol notes

The wire protocol is defined in `hardware/fx2_bench/PROTOCOL.md`: vendor control requests 0x30 to 0x90 on endpoint zero and the GET_INFO record shared with the station image (`hardware/fx2_station_io/README.md`). It is our own design, written for this project; no firmware exists yet.

| Fact | Source | Status |
|---|---|---|
| GET_INFO record layout and request 0x01 | `hardware/fx2_station_io/README.md`, confirmed on a real board 2026-10-30 | confirmed there |
| requests 0x30 to 0x90 and their payloads | our design in `PROTOCOL.md` | not implemented in firmware, simulated only |
| 0xA0 to 0xAF reserved | Cypress EZ-USB technical reference manual | published fact |
| pins, rates, limits | our design | unverified |

Nothing in this module comes from vendor source, firmware, drivers or help text.
