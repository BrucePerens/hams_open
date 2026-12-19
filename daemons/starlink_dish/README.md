# starlink_dish

Reads the Starlink dish's unofficial local gRPC API and sets its snow-melt heater mode. No `.proto` file is used: the few messages needed are coded by field number (`src/dish.rs`), taken from the descriptors the dish serves through gRPC reflection (2026-12-19, software `2026.12.09.mr93135`, hardware `rev3_proto2`).

```
starlink-dish [--host 192.168.100.1:9200] status
starlink-dish config
starlink-dish set-snow-melt <auto|on|off> --yes-really
```

`status` prints connection, outage, alerts (`is_heating`, `thermal_throttle`, `motors_stuck`, ...), obstruction, config, uptime and power (latest and 15-minute mean, from the dish history). `set-snow-melt` is refused unless a connected dish answers `get_status` first and unless `--yes-really` is given; it applies only `snow_melt_mode` (`DishConfig` field 1: AUTO=0, ALWAYS_ON=1, ALWAYS_OFF=2, with `apply_snow_melt_mode` = field 1001 true). Timeouts are 5 s per call.

The dish management address is reachable only from the dish's own LAN (here through the router).

Cross build for the Pi (aarch64 musl, no C toolchain needed):
`RUSTFLAGS="-C linker-flavor=ld.lld -C link-self-contained=yes -C target-feature=+crt-static" CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld cargo build --release --target aarch64-unknown-linux-musl`.

Stories and anchors: `docs/stories/starlink_dish.md`.
