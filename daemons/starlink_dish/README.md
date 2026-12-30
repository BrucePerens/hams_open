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

## Data structures

### `SnowMelt` [@ANCHOR: starlink_dish_struct_snow_melt]

`src/dish.rs`. The dish's snow-melt heater mode (DishConfig.SnowMeltMode): `Auto` (0), the dish heats when it senses snow; `On` (1), the heater is always on; and `Off` (2), it is never on. The discriminants are the values on the wire.

### `Config` [@ANCHOR: starlink_dish_struct_config]

`src/dish.rs`. The settings the dish reports; a field absent from the reply takes the protocol default. `snow_melt` is the heater mode, `power_save_mode` whether power saving is enabled, `power_save_start_minutes` its start in minutes after midnight UTC, and `power_save_duration_minutes` its length.

### `Status` [@ANCHOR: starlink_dish_struct_status]

`src/dish.rs`. What the dish's status and history say. `id`, `hardware_version`, `software_version`, `uptime_s`; `connected` (RF ready and no outage) and `outage` its cause; `alerts` each alert and whether raised; `currently_obstructed` and `fraction_obstructed`; `config` when embedded; and `power_w` and `power_avg_w`, the latest and 15-minute mean power draw.

### `Dish` [@ANCHOR: starlink_dish_struct_dish]

`src/dish.rs`. One dish to talk to. `addr` is the `host:port` of its local gRPC endpoint and `timeout` the bound on each call, so an unreachable dish cannot hang the caller. The value holds no connection; each call makes its own.

### `Error` [@ANCHOR: starlink_dish_struct_error]

`src/grpc.rs`. Everything that can go wrong talking to the dish: `Transport`, a TCP, HTTP/2 or timeout failure; `Status`, a non-zero grpc-status with its message; `Protocol`, a reply that was not what the protocol promises; and `Refused`, an error reported by the dish or a safety rule refusing the request.

### `Args` [@ANCHOR: starlink_dish_struct_args]

`src/main.rs`. The command line of the `starlink-dish` tool. `host` is the dish's gRPC address, by default 192.168.100.1:9200, the address every dish answers on from its own network, and `cmd` is the subcommand to run.

### `Cmd` [@ANCHOR: starlink_dish_struct_cmd]

`src/main.rs`. The subcommands: `Status` prints connection, alerts, obstruction, heater mode, uptime and power; `Config` prints the dish configuration; and `SetSnowMelt` changes the heater `mode`, the only write the tool can make, and requires `yes_really`.

### `Mode` [@ANCHOR: starlink_dish_struct_mode]

`src/main.rs`. The heater mode as typed on the command line: `Auto`, `On` or `Off`. It is converted to the dish's `SnowMelt` value before the change is sent, and exists so the argument parser can list and check the accepted words.

### `Value` [@ANCHOR: starlink_dish_struct_value]

`src/wire.rs`. One decoded protocol-buffer field value, by wire type: `Varint` for integers, booleans and enumerations; `Fixed64` for doubles and fixed64; `Bytes` for strings, byte fields and sub-messages, borrowed from the reply; and `Fixed32` for floats and fixed32.
