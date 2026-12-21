# fx2 functions

The functions of `src/fx2/mod.rs`, `proto.rs` and `usb.rs` (the FX2LP bench board). Tests are in `src/fx2/tests.rs`.

### `parse_config` [@ANCHOR: fx2_config]

Reads usb_id, max_on_ms (1 to 5000) and reserved_pins (0 to 15); a bad value fails at config load.

### `parse_info` [@ANCHOR: fx2_parse_info]

Decodes the GET_INFO record: byte 0 is the length, unknown trailing bytes are ignored, an unknown major version or a short record is refused.

### `encode_info` [@ANCHOR: fx2_encode_info]

Builds a GET_INFO record (tests and the simulator only).

### `instrument` [@ANCHOR: fx2_instrument]

Picks the fx2 entry a call is for: the named one or the only one.

### `call_with` [@ANCHOR: fx2_call_with]

Tier check, then dispatch to the tool; the connector is the way to reach the board (libusb or the simulator).

### `open` [@ANCHOR: fx2_open]

Opens the link, reads GET_INFO (three tries), refuses the station image, any other device type and an image without hardware on-time limit, heartbeat and release on reset, before any other request.

### `Board::need` [@ANCHOR: fx2_need_cap]

Refuses a tool whose capability flag the board does not report.

### `Board::read` [@ANCHOR: fx2_read]

A read request, repeated up to three times on a link error; a STALL is a refusal and is not repeated.

### `Board::send` [@ANCHOR: fx2_send]

A request that changes the board, sent once and never repeated blind.

### `Board::pins` [@ANCHOR: fx2_pins]

PIN_GET: the output-enable mask and the level of every pin.

### `Board::release` [@ANCHOR: fx2_release]

RELEASE_ALL and a readback that no output is enabled, three tries; failure gives the loud unplug message.

### `Board::make_output` [@ANCHOR: fx2_make_output]

PIN_CONFIG: enables an output with the maximum on-time the firmware requires.

### `Board::output_pin` [@ANCHOR: fx2_output_pin]

An output pin 0 to 7 that GET_INFO reports as drivable and the config has not reserved.

### `Board::not_reserved` [@ANCHOR: fx2_not_reserved]

Refuses a pin listed in reserved_pins.

### `Board::guarded` [@ANCHOR: fx2_guarded]

Runs a driving body, then always releases every output and verifies; reports both the body's error and a failed release.

### `int` [@ANCHOR: fx2_int_arg]

An integer argument, present or defaulted, in range; the error names the range and its cause.

### `flag` [@ANCHOR: fx2_flag]

A boolean argument that may be absent but not anything else.

### `hex_bytes` [@ANCHOR: fx2_hex_arg]

Hex text to 1 to 32 bytes.

### `caps_list` [@ANCHOR: fx2_caps_list]

Capability flag names for the info answer.

### `speed` [@ANCHOR: fx2_speed]

I2C speed argument: 100 or 400 kHz.

### `addr7` [@ANCHOR: fx2_addr7]

A 7-bit I2C address 0x08 to 0x77.

### `open_usb` [@ANCHOR: fx2_open_usb]

Finds the board by USB id (and serial), refuses an ambiguous match, opens it with libusb.

### `info` [@ANCHOR: fx2_info]

bench_fx2_info.

### `gpio_read` [@ANCHOR: fx2_gpio_read]

bench_fx2_gpio_read.

### `gpio_write` [@ANCHOR: fx2_gpio_write]

Drives one pin for hold_ms with the heartbeat kept alive, then releases and verifies.

### `safe_state` [@ANCHOR: fx2_safe_state]

Releases all outputs and verifies.

### `i2c_scan` [@ANCHOR: fx2_i2c_scan]

Empty writes to 0x08..0x77; a STALL is no acknowledge, a link error aborts.

### `i2c_read` [@ANCHOR: fx2_i2c_read]

Optional register write without stop, then the read.

### `i2c_write` [@ANCHOR: fx2_i2c_write]

Writes to one address; dry_run sends nothing.

### `spi_transfer` [@ANCHOR: fx2_spi_transfer]

Three output pins and one input, checked distinct, driven inside the guard.

### `capture` [@ANCHOR: fx2_capture]

Starts a capture, waits up to 2 s, fetches the samples in 64-byte chunks, counts changes per channel.

### `pulse` [@ANCHOR: fx2_pulse]

A pulse train timed by the board; width limited by max_on_ms, train by 10 s.

### `frequency` [@ANCHOR: fx2_frequency]

Counts edges over a gate and reports hertz; flags values above the 100 kHz design limit.

### `self_test` [@ANCHOR: fx2_self_test]

The board's self-test mask, with named checks.

### `UsbFx2::control_in` [@ANCHOR: fx2_usb_control_in]

A vendor IN control transfer with a one-second timeout; a pipe error is a STALL (a refusal), anything else a link error.

### `UsbFx2::control_out` [@ANCHOR: fx2_usb_control_out]

A vendor OUT control transfer, same error mapping.

