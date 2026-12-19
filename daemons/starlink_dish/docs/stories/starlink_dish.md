# starlink_dish

Client and CLI (`starlink-dish status|config|set-snow-melt <auto|on|off>`) for the Starlink dish's local gRPC API (`SpaceX.API.Device.Device/Handle`, plain h2c on `192.168.100.1:9200`). The message layout was read from the dish itself through gRPC reflection. `seplos_rs` is the planned user (heater policy, see `README.md`).

- [@ANCHOR: starlink_dish_grpc_call] `grpc.rs` `call`: One unary gRPC call over plain HTTP/2 with a deadline over connect, request and reply; a non-zero grpc-status, a compressed or truncated frame, or a timeout is an error.
- [@ANCHOR: starlink_dish_parse_status] `dish.rs` `parse_status`: The dish counts as connected when its RF is ready and no outage is in progress; every known alert is listed with its raised/not-raised state, the snow-melt mode comes from the config the status embeds.
- [@ANCHOR: starlink_dish_history_power] `dish.rs` `history_power`: Power draw is the newest sample of the dish's 900-second history ring (index `(current - 1) % 900`) and the mean of the finite samples.
- [@ANCHOR: starlink_dish_parse_config] `dish.rs` `parse_config`: The configuration shows the snow-melt mode (auto, on, off) and the power-save settings; an absent field is the proto default.
- [@ANCHOR: starlink_dish_snow_melt_request] `dish.rs` `snow_melt_request`: The only write is `dish_set_config` with `DishConfig.snow_melt_mode` and `apply_snow_melt_mode = true`; no other field is applied.
- [@ANCHOR: starlink_dish_set_snow_melt] `dish.rs` `Dish::set_snow_melt`: A change is sent only after a `get_status` answer showing a connected dish, and succeeds only when the dish echoes the requested mode and no error text.
- [@ANCHOR: starlink_dish_main] `main.rs` `main`: Output is JSON on stdout and errors are JSON on stderr with exit 1; `set-snow-melt` does nothing without `--yes-really`.
