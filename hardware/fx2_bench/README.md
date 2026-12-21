# FX2LP bench instrument (device type 0x0002)

The bench image of the FX2 pair (the station I/O image is `../fx2_station_io/`). Status: the wire protocol is defined in
`PROTOCOL.md`, the host driver and its simulated board are in `daemons/bench_mcp/src/fx2/`; the firmware is not written
(it will be built on `../fx2_station_io/core`, which needs a board on the bench to test). Licence AGPL-3.0-or-later.
