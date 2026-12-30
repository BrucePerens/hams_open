# waveshare_relay

A Rust library and command-line tool, `waveshare-relay`, for the Waveshare Modbus POE ETH Relay 30CH: a board with 30 relays
(1 NO + 1 NC contact each, up to 10 A 250 V AC or 10 A 30 V DC) that is controlled over Ethernet and can be powered by PoE.
It is written for shell scripts (for example the probe and emergency scripts on a station Raspberry Pi): plain text output,
JSON on request, and exit codes a script can test. No dependencies beyond the Rust standard library.

## Status

| Piece | State |
|---|---|
| Frames (CRC, RTU over TCP, Modbus TCP) | checked byte for byte against every example frame in Waveshare's development protocol |
| Library and CLI | tested against a fake board (a real TCP server on 127.0.0.1) in both modes |
| Real board | **not yet tested** (verified=unverified): no board was available when this was written |

## Using it

```
waveshare-relay [--config FILE] [--host H] [--port P] [--mode rtu|tcp] [--unit U] [--timeout-ms MS] [--json] COMMAND
```

| Command | Effect | Output |
|---|---|---|
| `status` | read all 30 relays | 30 lines `N on` / `N off`; with `--json` `{"relays":[false,true,...]}` (index 0 is channel 1) |
| `status N` | read relay N | `on` or `off`; with `--json` `{"channel":N,"on":true}` |
| `on N`, `off N`, `toggle N` | switch relay N | nothing |
| `all-on`, `all-off`, `all-toggle` | switch every relay at once | nothing |
| `flash-on N MS` | relay N on for MS ms, then off (board-timed) | nothing |
| `flash-off N MS` | relay N off for MS ms, then on (board-timed) | nothing |
| `version` | board software version | for example `V1.00` |

Channels are numbered 1 to 30, as printed on the board (channel N is Modbus coil address N-1). MS is a multiple of 100 from
100 to 3,276,700. A write returns only after the board has echoed it, so exit 0 means the board accepted the command.

Exit status: **0** success; **1** the board could not be reached, timed out, refused the request (Modbus exception) or sent a
malformed reply; **2** usage or config error (bad channel, interval, option, unreadable config file, no host). Usage errors
are found before any connection is made, so a typo never reaches the board. Messages go to stderr.

Settings are read from `/etc/hams/waveshare-relay.conf` when it exists (a missing default file is not an error; a file named
with `--config` must exist), then the flags override them. The file has `key = value` lines, `#` comments, and the keys
`host`, `port`, `mode`, `unit`, `timeout_ms`; see `waveshare-relay.conf.example`. Defaults: mode `rtu`, port 4196 in RTU mode
and 502 in TCP mode, unit 1, timeout 2000 ms.

Install: `cargo build --release --target aarch64-unknown-linux-gnu` (or natively on the Pi), copy
`target/.../release/waveshare-relay` to `/usr/local/bin/`, and the example config to `/etc/hams/waveshare-relay.conf` with the
board's address.

## The board's protocol

Sources: Waveshare's wiki page [Modbus POE ETH Relay 30CH](https://www.waveshare.com/wiki/Modbus_POE_ETH_Relay_30CH) (also
distributed as a PDF of the same page, for example the copy at
<https://static.chipdip.ru/lib2/a/226/DOC067226611.pdf>, which is what was read; Waveshare's wiki refuses automated fetches),
its "Modbus RTU Development Protocol V2" section, the vendor's demo code
[Modbus_POE_ETH_Relay_30CH_Code.zip](https://files.waveshare.com/wiki/Modbus-POE-ETH-Relay-30CH/Modbus_POE_ETH_Relay_30CH_Code.zip)
(ports 4196 and 502), and the matching protocol page of the sibling 8-channel board,
[Modbus POE ETH IO 8CH development protocol](https://docs.waveshare.com/RS232-RS485-CAN-DALI2/Modbus_POE_ETH_IO_8CH/Development-Protocol).
Facts were taken; no vendor code was copied.

**Network.** The board is a serial-to-Ethernet server (Waveshare's RS485 TO ETH (B) module, configured with the Windows tool
VirCom or a web page at the board's address) in front of a relay controller with a fixed 115200 baud serial link. Factory
IP address 192.168.1.200 (static), working mode TCP server. Two framings, chosen in VirCom under Advanced Settings, Transfer
Protocol:

| Transfer Protocol | Framing on TCP | Port | `--mode` |
|---|---|---|---|
| None (factory) | Modbus RTU frames passed through unchanged: unit, PDU, CRC-16 (low byte first) | 4196 | `rtu` |
| Modbus TCP | 7-byte MBAP header (transaction id, protocol 0, length, unit), PDU, no CRC | 502 | `tcp` |

Waveshare says the Modbus gateway type must be set to "non-storage" (multi-host non-storage): the factory "storage" type
polls the controller by itself and can make it miss queries. The unit (device) address is fixed at 1 on the 30CH; exceptions
come back as function + 0x80 and one exception code (1 illegal function, 2 illegal address, 3 illegal value, 4 server failure,
5 acknowledge, 6 busy).

**Registers.**

| Address | Meaning | Values | Functions |
|---|---|---|---|
| 0x0000-0x001D | relay 1-30 | write 0xFF00 on, 0x0000 off, 0x5500 toggle; read as coils | 0x01, 0x05, 0x0F |
| 0x00FF | all relays | 0xFF00 on, 0x0000 off, 0x5500 toggle | 0x05 |
| 0x0100-0x011D | relay 1-30 toggle | 0xFF00 toggle, 0x0000 unchanged | 0x05, 0x0F |
| 0x01FF | all relays toggle | 0xFF00 toggle, 0x0000 unchanged | 0x05 |
| 0x0200-0x021D | relay 1-30 flash on | interval in 100 ms units, max 0x7FFF | 0x05 |
| 0x0400-0x041D | relay 1-30 flash off | interval in 100 ms units, max 0x7FFF | 0x05 |
| 4x4000 | device address | read (0x0001) | 0x03 |
| 4x8000 | software version | 0x0064 = V1.00, 0x00C8 = V2.00 | 0x03 |

The 30CH has no digital inputs (function 0x02 is not listed for it). A 0x05 write is answered with an echo of the request.
Read coils (0x01) answers a byte count and the states packed least-significant bit first (bit 0 of the first byte is the
first relay requested). Write multiple coils (0x0F) is listed but this tool does not use it.

**Example frames (RTU, unit 1).** Relay 1 on `01 05 00 00 FF 00 8C 3A`; relay 1 off `01 05 00 00 00 00 CD CA`; relay 1 toggle
`01 05 00 00 55 00 F2 9A`; all on `01 05 00 FF FF 00 BC 0A`; all off `01 05 00 FF 00 00 FD FA`; read all 30
`01 01 00 00 00 1E BC 02`, answer with all off `01 01 04 00 00 00 00 FB D1`; relay 1 flash on 700 ms
`01 05 02 00 00 07 8D B0`; relay 1 flash off 500 ms `01 05 04 00 00 05 0C F9`; read version `01 03 80 00 00 01 AD CA`. The
same relay-1-on request in Modbus TCP is `00 00 00 00 00 06 01 05 00 00 FF 00`.

**Flash.** The vendor text names the commands "flash on" and "flash off" with an interval; the meaning used here (flash on:
close for the interval, then open; flash off: open for the interval, then close) is Waveshare's description of the same
commands on its other Modbus relay boards and is verified=unverified on the 30CH.

## Safety

The relays may switch power to radios and other station equipment. Nothing in this crate switches a relay by itself: every
write is an explicit command. Test against a real board with `status` (read-only) first.

## Function reference

Every entry is a semantic anchor in `src/` with a test citing it (`// Tests [@ANCHOR: ...]`) in `src/tests.rs`,
`tests/board.rs` or `tests/cli.rs`. Nothing here keys a transmitter, so no transmit lock, band check or transmit gate applies;
what a relay switches is up to the station wiring. The library is blocking (std `TcpStream`, one request in flight per
`RelayBoard`, `&mut self`); there are no threads, no files other than the config file, and no secrets.

### `CHANNELS`, `ALL_RELAYS`, `RTU_PORT`, `TCP_PORT`, `FLASH_MAX_UNITS` (`lib.rs`)

Constants: 30 channels; coil address 0x00FF for all relays; default ports 4196 (RTU over TCP) and 502 (Modbus TCP); the
largest flash interval, 0x7FFF units of 100 ms.

### `enum Mode` (`lib.rs`) [@ANCHOR: waveshare_relay:waveshare_mode_enum]

How Modbus frames travel on the TCP connection. Plain `Copy` value, no serialized form other than the config/flag words
`rtu` and `tcp`.

| Variant | Meaning |
|---|---|
| `Rtu` | Modbus RTU frames (unit, PDU, CRC-16 low byte first) sent unchanged over TCP; the board's factory setting, port 4196 |
| `Tcp` | Modbus TCP: 7-byte MBAP header (transaction id, protocol id 0, length, unit) then the PDU, no CRC; port 502 |

### `Mode::parse(text: &str) -> Option<Mode>` (`lib.rs`) [@ANCHOR: waveshare_relay:waveshare_mode_parse]

| Argument | Meaning |
|---|---|
| `text` | `rtu` or `tcp`, any letter case |

Returns `Some(Mode)` for those two words and `None` for anything else (the caller turns `None` into a usage error). Pure.

### `Mode::default_port(self) -> u16` (`lib.rs`) [@ANCHOR: waveshare_relay:waveshare_mode_default_port]

The board's port for the mode: 4196 for `Rtu`, 502 for `Tcp`. Used when no port is configured. Pure and total.

### `enum Action` (`lib.rs`) [@ANCHOR: waveshare_relay:waveshare_action_enum]

What a function 0x05 write does to a relay or to all relays.

| Variant | Value word | Effect |
|---|---|---|
| `On` | 0xFF00 | relay energised (NO contact closed) |
| `Off` | 0x0000 | relay released |
| `Toggle` | 0x5500 | relay changes state |

### `Action::value(self) -> u16` (`lib.rs`) [@ANCHOR: waveshare_relay:waveshare_action_value]

The value word of the table above, sent big-endian as bytes 3-4 of the PDU. Pure and total.

### `enum Flash` (`lib.rs`) [@ANCHOR: waveshare_relay:waveshare_flash_enum]

The two board-timed commands. `On` (address high byte 0x02): relay on for the interval, then off. `Off` (high byte 0x04):
relay off for the interval, then on. The board does the timing; the tool returns as soon as the board echoes the command.

### `enum Error` (`lib.rs`) [@ANCHOR: waveshare_relay:waveshare_error_enum]

| Variant | When | CLI exit |
|---|---|---|
| `BadChannel(u16)` | a channel outside 1..=30; nothing is sent | 2 |
| `BadInterval(u64)` | a flash interval (ms) that is 0, not a multiple of 100, or above 3,276,700; nothing is sent | 2 |
| `Io(std::io::Error)` | name resolution, connect, send or receive failed, including a timeout | 1 |
| `Exception(function, code)` | the board answered with a Modbus exception for that request function | 1 |
| `BadReply(String)` | wrong CRC, unit, function, transaction, length, MBAP header, or a write echo that differs | 1 |

### `Error::fmt` (`Display`, `lib.rs`) [@ANCHOR: waveshare_relay:waveshare_error_display]

One plain sentence per variant, for example `board refused function 0x05: Modbus exception 3 (illegal data value)` or
`channel 31 is outside 1..=30`. The CLI prints it after `waveshare-relay: ` on stderr.

### `Error::from(std::io::Error)` (`lib.rs`) [@ANCHOR: waveshare_relay:waveshare_error_from_io]

Wraps any I/O error as `Error::Io`, so `?` works on socket calls. Total.

### `exception_name(code: u8) -> &'static str` (`lib.rs`) [@ANCHOR: waveshare_relay:waveshare_exception_name]

The standard Modbus name of exception codes 1 to 6 (illegal function, illegal data address, illegal data value, server
failure, acknowledge, server busy); `unknown` for any other code. Pure.

### `crc16(data: &[u8]) -> u16` (`lib.rs`) [@ANCHOR: waveshare_relay:waveshare_crc16]

Modbus CRC-16: initial value 0xFFFF, reflected polynomial 0xA001, over every byte of `data` (unit address through the last
PDU byte). The result goes on the wire low byte first. Pure and total; an empty slice gives 0xFFFF.

### `channel_address(channel: u16) -> Result<u16, Error>` (`lib.rs`) [@ANCHOR: waveshare_relay:waveshare_channel_address]

| Argument | Meaning |
|---|---|
| `channel` | 1-based relay number, 1..=30 as printed on the board |

Returns the coil address `channel - 1` (0x0000..=0x001D), or `Error::BadChannel(channel)` for 0 or above 30. Pure.

### `flash_units(ms: u64) -> Result<u16, Error>` (`lib.rs`) [@ANCHOR: waveshare_relay:waveshare_flash_units]

| Argument | Meaning |
|---|---|
| `ms` | flash interval in milliseconds; a multiple of 100 from 100 to 3,276,700 |

Returns `ms / 100`, the board's unit (1..=0x7FFF), or `Error::BadInterval(ms)`. Intervals are not rounded, so a script gets
exactly what it asked for or an error. Pure.

### `pdu(function: u8, a: u16, b: u16) -> Vec<u8>` (`lib.rs`) [@ANCHOR: waveshare_relay:waveshare_pdu]

Builds the 5-byte PDU `[function, a_hi, a_lo, b_hi, b_lo]`, the shape of read coils (a = start, b = count), read holding
registers (a = register, b = count) and write single coil (a = address, b = value). Pure, no checks.

### `frame(mode: Mode, unit: u8, transaction: u16, pdu: &[u8]) -> Vec<u8>` (`lib.rs`) [@ANCHOR: waveshare_relay:waveshare_frame]

| Argument | Meaning |
|---|---|
| `mode` | framing |
| `unit` | Modbus unit address (1 for the 30CH) |
| `transaction` | MBAP transaction id (`Tcp` only; ignored for `Rtu`) |
| `pdu` | request PDU from `pdu` |

`Rtu`: `unit, pdu..., crc_lo, crc_hi`. `Tcp`: `transaction (2, big-endian), 0, 0, length (2, big-endian, = pdu length + 1),
unit, pdu...`. Pure.

### `struct RelayBoard` (`lib.rs`) [@ANCHOR: waveshare_relay:waveshare_relay_board_struct]

One open connection to a board. Fields are private.

| Field | Meaning |
|---|---|
| `stream` | the connected `TcpStream`, with read and write timeouts set and Nagle off |
| `mode` | framing used on it |
| `unit` | unit address sent and expected back |
| `transaction` | next MBAP transaction id; starts at 0, wraps at 65535 |

Owned by the caller; dropping it closes the connection. One request at a time (`&mut self`); not shared between threads.

### `RelayBoard::connect(host, port, mode, unit, timeout) -> Result<RelayBoard, Error>` (`lib.rs`) [@ANCHOR: waveshare_relay:waveshare_connect]

| Argument | Type | Meaning |
|---|---|---|
| `host` | `&str` | name or IP address |
| `port` | `u16` | TCP port (4196 or 502 usually) |
| `mode` | `Mode` | framing |
| `unit` | `u8` | unit address |
| `timeout` | `Duration` | for the connect and every later read and write |

Resolves `host` and tries each address in turn with `connect_timeout`; returns the first connection. Errors: `Io` with the
last connect error, or a "did not resolve" error when the name gives no address. Blocks up to `timeout` per address. Sends
nothing.

### `RelayBoard::transact(&mut self, request: &[u8]) -> Result<Vec<u8>, Error>` (`lib.rs`) [@ANCHOR: waveshare_relay:waveshare_transact]

Frames `request` (a PDU), sends it, reads one reply and returns the reply PDU (function code first, no unit, CRC or header).
A reply whose function is the request's plus 0x80 is `Exception(function, code)`; any other function mismatch is `BadReply`.
Errors from sending and reading are `Io`. Blocks up to the timeout per read. Advances the transaction id.

### `RelayBoard::read_exact(&mut self, n: usize)` (`lib.rs`, private) [@ANCHOR: waveshare_relay:waveshare_read_exact]

Reads exactly `n` bytes from the socket or fails with `Io` (timeout or closed connection).

### `RelayBoard::read_rtu(&mut self)` (`lib.rs`, private) [@ANCHOR: waveshare_relay:waveshare_read_rtu]

Reads one RTU reply, using the function code to find its length: exception (function with bit 7 set) 1 more byte; functions
0x01-0x04 a byte count then that many bytes; any other function 4 bytes (the 0x05/0x06/0x0F echo). Then the 2 CRC bytes.
Checks the CRC and the unit (`BadReply` otherwise) and returns the PDU.

### `RelayBoard::read_tcp(&mut self, txn: u16)` (`lib.rs`, private) [@ANCHOR: waveshare_relay:waveshare_read_tcp]

Reads the 7-byte MBAP header and the `length - 1` bytes it announces. `BadReply` when the protocol id is not 0, the length
is outside 2..=254, the transaction id is not `txn`, or the unit differs. Returns the PDU.

### `RelayBoard::write_single(&mut self, address: u16, value: u16)` (`lib.rs`, private) [@ANCHOR: waveshare_relay:waveshare_write_single]

Sends function 0x05 with `address` and `value` and requires the reply to echo the request exactly (`BadReply` otherwise).
Used by `set`, `set_all` and `flash`.

### `RelayBoard::status(&mut self) -> Result<Vec<bool>, Error>` (`lib.rs`) [@ANCHOR: waveshare_relay:waveshare_status]

Read coils (0x01) from address 0, count 30. Returns 30 booleans, index 0 = channel 1, `true` = on. `BadReply` unless the
answer has exactly 4 data bytes and a byte count of 4. Read-only: does not change any relay.

### `RelayBoard::set(&mut self, channel: u16, action: Action) -> Result<(), Error>` (`lib.rs`) [@ANCHOR: waveshare_relay:waveshare_set]

Switches one relay (`channel` 1..=30) with function 0x05 at address `channel - 1`. `BadChannel` is returned before anything is
sent. Returns after the board's echo.

### `RelayBoard::set_all(&mut self, action: Action) -> Result<(), Error>` (`lib.rs`) [@ANCHOR: waveshare_relay:waveshare_set_all]

Switches all 30 relays with one 0x05 write to address 0x00FF. Returns after the echo.

### `RelayBoard::flash(&mut self, channel: u16, kind: Flash, ms: u64) -> Result<(), Error>` (`lib.rs`) [@ANCHOR: waveshare_relay:waveshare_flash]

| Argument | Meaning |
|---|---|
| `channel` | 1..=30 |
| `kind` | `Flash::On` (address 0x0200 + channel - 1) or `Flash::Off` (0x0400 + channel - 1) |
| `ms` | interval, multiple of 100 ms, 100..=3,276,700 |

Writes the interval in 100 ms units with function 0x05. `BadChannel`/`BadInterval` are returned before sending. The board
times the pulse; this returns at once after the echo.

### `RelayBoard::version(&mut self) -> Result<u16, Error>` (`lib.rs`) [@ANCHOR: waveshare_relay:waveshare_version]

Reads holding register 0x8000 (function 0x03, count 1) and returns its value; divide by 100 for the version (0x00C8 = 200 =
V2.00). `BadReply` unless the answer is a 2-byte register.

### `struct Settings` (`config.rs`) [@ANCHOR: waveshare_relay:waveshare_settings_struct]

The connection settings, filled from defaults, then the config file, then flags. `DEFAULT_PATH` is
`/etc/hams/waveshare-relay.conf`.

| Field | Type | Default | Meaning |
|---|---|---|---|
| `host` | `Option<String>` | `None` | board address; the CLI refuses to connect without one |
| `port` | `Option<u16>` | `None` | TCP port; `None` means the mode's default |
| `mode` | `Mode` | `Rtu` | framing |
| `unit` | `u8` | 1 | Modbus unit address |
| `timeout_ms` | `u64` | 2000 | connect/read/write timeout, above 0 |

### `Settings::default()` (`config.rs`) [@ANCHOR: waveshare_relay:waveshare_settings_default]

The defaults of the table above.

### `Settings::port(&self) -> u16` (`config.rs`) [@ANCHOR: waveshare_relay:waveshare_settings_port]

The configured port, or `mode.default_port()` when none is set, so switching `mode` also switches the default port.

### `Settings::apply(&mut self, key: &str, value: &str) -> Result<(), String>` (`config.rs`) [@ANCHOR: waveshare_relay:waveshare_settings_apply]

Sets one setting. Keys: `host` (any text), `port` (u16), `mode` (`rtu`/`tcp`), `unit` (u8), `timeout_ms` (u64 above 0). An
unknown key or a value that does not parse is an error message; the setting is then unchanged.

### `Settings::apply_file(&mut self, text: &str) -> Result<(), String>` (`config.rs`) [@ANCHOR: waveshare_relay:waveshare_settings_apply_file]

Applies a config file's text line by line: everything after `#` is a comment, blank lines are skipped, other lines must be
`key = value` (spaces around both trimmed). The first bad line stops it with `line N: ...`; lines before it stay applied.

### `struct Cli` (`main.rs`) [@ANCHOR: waveshare_relay:waveshare_cli_struct]

One parsed command line: `settings` (file then flags), `json` (`--json` given), `command` (the non-option words in order).

### `parse(args: &[String]) -> Result<Cli, String>` (`main.rs`) [@ANCHOR: waveshare_relay:waveshare_cli_parse]

Splits the arguments (without the program name) into options and command words; options may appear anywhere. Reads
`--config FILE` (must exist) or else `DEFAULT_PATH` (skipped when missing, an error when unreadable), then applies the flags
`--host --port --mode --unit --timeout-ms`. `--help`/`-h` returns an empty error, which `main` treats as "print usage, exit 0".
Any other problem (unknown option, missing value, bad value, no command) is a message and exit 2.

### `number<T>(what: &str, text: Option<&String>) -> Result<T, String>` (`main.rs`) [@ANCHOR: waveshare_relay:waveshare_cli_number]

Parses a positional number, with `missing <what>` or `bad <what> "<text>"` as the error.

### `render_status(states: &[bool], only: Option<u16>, json: bool) -> String` (`main.rs`) [@ANCHOR: waveshare_relay:waveshare_cli_render_status]

Formats a status: all channels as `N on|off` lines or `{"relays":[...]}`; one channel (`only`, already range-checked) as
`on|off` or `{"channel":N,"on":B}`. Pure.

### `enum Failure` (`main.rs`) [@ANCHOR: waveshare_relay:waveshare_cli_failure_enum]

`Usage(String)` (exit 2) or `Board(Error)` (exit 1).

### `Failure::from(Error)` (`main.rs`) [@ANCHOR: waveshare_relay:waveshare_cli_failure_from]

`BadChannel` and `BadInterval` become `Usage`; every other library error becomes `Board`.

### `execute(cli: &Cli) -> Result<Option<String>, Failure>` (`main.rs`) [@ANCHOR: waveshare_relay:waveshare_cli_execute]

Checks the whole command (name, arity, channel, interval) and that a host is set, then connects and runs it. Returns the
text to print (`status`, `version`) or `None` (switching commands). One connection per run.

### `main()` (`main.rs`) [@ANCHOR: waveshare_relay:waveshare_cli_main]

Runs `parse` and `execute`, prints the result on stdout and errors on stderr, and returns exit status 0, 1 or 2 as above.

### `Op` [@ANCHOR: waveshare_cli_op]

The parsed command of the `waveshare_relay` command-line tool, local to `execute`: `Status` of one channel or all, `Set` one channel on, off or toggled, `All` channels at once, `Flash` a channel on or off for a number of milliseconds, and `Version`. The whole command is checked before the board is contacted.
