# starlink_dish

Client and CLI (`starlink-dish status|config|set-snow-melt <auto|on|off>`) for the Starlink dish's local gRPC API (`SpaceX.API.Device.Device/Handle`, plain h2c on `192.168.100.1:9200`). The message layout was read from the dish itself through gRPC reflection. `seplos_rs` is the planned user (heater policy, see `README.md`).

- [@ANCHOR: starlink_dish_grpc_call] `grpc.rs` `call`: One unary gRPC call over plain HTTP/2 with a deadline over connect, request and reply; a non-zero grpc-status, a compressed or truncated frame, or a timeout is an error.
- [@ANCHOR: starlink_dish_wire_as_f64] `wire.rs` `Value::as_f64`: A float or double field reads as a number; any other kind reads as absent.
- [@ANCHOR: starlink_dish_wire_fields] `wire.rs` `fields`: A message splits into (field number, value) pairs; bytes that are not valid wire format give no fields at all, never a panic.
- [@ANCHOR: starlink_dish_wire_varint] `wire.rs` `varint`: A varint of up to ten bytes is read; a longer or cut-off one is invalid.
- [@ANCHOR: starlink_dish_wire_put_varint] `wire.rs` `put_varint`: Integers are written in the base-128 varint form.
- [@ANCHOR: starlink_dish_wire_put_field_bytes] `wire.rs` `put_field_bytes`: A sub-message or string is written as field number, length, data.
- [@ANCHOR: starlink_dish_grpc_error_display] `grpc.rs` `Error::fmt`: Every error prints as one line naming its kind (transport, grpc status, protocol, refused).
- [@ANCHOR: starlink_dish_grpc_call_inner] `grpc.rs` `call_inner`: The request is one 5-byte-framed message POSTed on a fresh HTTP/2 connection and the whole reply body is read before the trailers decide success.
- [@ANCHOR: starlink_dish_grpc_status] `grpc.rs` `grpc_status`: The grpc-status and grpc-message headers or trailers give the call result.
- [@ANCHOR: starlink_dish_grpc_unframe] `grpc.rs` `unframe`: A reply body splits into its messages; compression or a cut-off frame is an error.
- [@ANCHOR: starlink_dish_snow_melt_from_wire] `dish.rs` `SnowMelt::from_wire`: Enum values 0, 1 and 2 are auto, on and off; any other value is unknown.
- [@ANCHOR: starlink_dish_snow_melt_name] `dish.rs` `SnowMelt::name`: The modes are named `auto`, `on` and `off` in JSON and on the command line.
- [@ANCHOR: starlink_dish_reply_text] `dish.rs` `text`: A text field is read as UTF-8, bad bytes replaced; any other kind reads as empty.
- [@ANCHOR: starlink_dish_reply_sub] `dish.rs` `sub`: The first length-delimited field with a given number is the sub-message wanted; absent is not an error.
- [@ANCHOR: starlink_dish_reply_payload] `dish.rs` `payload`: A reply whose `Response.status` code is non-zero is an error carrying the dish message; otherwise the wanted response field is returned (empty when absent).
- [@ANCHOR: starlink_dish_request] `dish.rs` `request`: A request is one `Request` field (get_status 1004, get_history 1007, dish_get_config 2011, dish_set_config 2010) holding its sub-message.
- [@ANCHOR: starlink_dish_handle] `dish.rs` `Dish::handle`: One `Handle` call must return exactly one reply message.
- [@ANCHOR: starlink_dish_status] `dish.rs` `Dish::status`: Status is `get_status` plus the power figures from `get_history`; a failing history call leaves the power fields empty instead of failing the status.
- [@ANCHOR: starlink_dish_parse_status] `dish.rs` `parse_status`: The dish counts as connected when its RF is ready and no outage is in progress; every known alert is listed with its raised/not-raised state, the snow-melt mode comes from the config the status embeds.
- [@ANCHOR: starlink_dish_history_power] `dish.rs` `history_power`: Power draw is the newest sample of the dish's 900-second history ring (index `(current - 1) % 900`) and the mean of the finite samples.
- [@ANCHOR: starlink_dish_parse_config] `dish.rs` `parse_config`: The configuration shows the snow-melt mode (auto, on, off) and the power-save settings; an absent field is the proto default.
- [@ANCHOR: starlink_dish_snow_melt_request] `dish.rs` `snow_melt_request`: The only write is `dish_set_config` with `DishConfig.snow_melt_mode` and `apply_snow_melt_mode = true`; no other field is applied.
- [@ANCHOR: starlink_dish_set_snow_melt] `dish.rs` `Dish::set_snow_melt`: A change is sent only after a `get_status` answer showing a connected dish, and succeeds only when the dish echoes the requested mode and no error text.
- [@ANCHOR: starlink_dish_main] `main.rs` `main`: Output is JSON on stdout and errors are JSON on stderr with exit 1; `set-snow-melt` does nothing without `--yes-really`.
