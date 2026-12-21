// SPDX-License-Identifier: AGPL-3.0-or-later
//! The FX2LP bench instrument (device type 0x0002 of the hams USB device family): pin I/O, I2C, SPI, logic capture,
//! pulses, frequency counting and a self test, over vendor control requests. The wire protocol is
//! `hardware/fx2_bench/PROTOCOL.md`; `proto.rs` mirrors it, `usb.rs` is the libusb transport and `testkit.rs` a simulated
//! board, which every test here runs against (no firmware image exists yet, see the protocol file).
//!
//! Safety shape, the same on every tool that drives a pin: the host names a maximum on-time for each output
//! (`PIN_CONFIG`; the firmware refuses an output without one), the tool keeps the board's heartbeat alive while it drives,
//! and every path ends with `RELEASE_ALL` and a readback that no output is enabled. A board whose GET_INFO is not the
//! bench type (the relay's station image included) is refused before any other request.
//!
//! Entry: `{"driver": "fx2", "tier": "read_config", "usb_id": "1209:0001", "serial": "<board serial>",
//! "max_on_ms": 1000, "reserved_pins": [7]}`; only `driver` is needed.

pub mod proto;
#[cfg(test)]
pub mod testkit;
#[cfg(test)]
mod tests;
pub mod usb;

use crate::config::{Instrument, Kind, Tier};
use proto::*;
use rmcp::model::Tool;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The most the owner may set `max_on_ms` to: the longest any output stays driven in one call.
const MAX_ON_CEILING_MS: u64 = 5000;
/// Reads are repeated this many times in all; a request that changes the board is never repeated blind.
const READ_TRIES: u32 = 3;
/// Pause between heartbeat reads while an output is held, milliseconds.
const BEAT_MS: u64 = 100;

/// The `fx2` settings of an instrument entry.
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// USB id of the board, `vvvv:pppp`. The development default is the shared pid.codes test id.
    pub usb_id: (u16, u16),
    /// The longest any output may stay driven in one call, milliseconds.
    pub max_on_ms: u16,
    /// Pins the tools never drive (wired to something the owner does not want moved).
    pub reserved_pins: Vec<u8>,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            usb_id: (0x1209, 0x0001),
            max_on_ms: 1000,
            reserved_pins: vec![],
        }
    }
}

/// Reads `usb_id`, `max_on_ms` and `reserved_pins`; a bad value is refused when the config file is read.
pub fn parse_config(c: &Value) -> Result<Config, String> {
    // [@ANCHOR: fx2_config]
    let mut cfg = Config::default();
    if let Some(v) = c.get("usb_id") {
        let s = v.as_str().ok_or("usb_id must be a string like 1209:0001")?;
        let (a, b) = s.split_once(':').ok_or("usb_id must look like 1209:0001")?;
        let p = |x: &str| {
            u16::from_str_radix(x, 16).map_err(|_| "usb_id must be two hex numbers".to_string())
        };
        cfg.usb_id = (p(a)?, p(b)?);
    }
    if let Some(v) = c.get("max_on_ms") {
        let x = v
            .as_u64()
            .ok_or("max_on_ms must be a whole number of milliseconds")?;
        if !(1..=MAX_ON_CEILING_MS).contains(&x) {
            return Err(format!("max_on_ms {x} must be 1 to {MAX_ON_CEILING_MS}"));
        }
        cfg.max_on_ms = x as u16;
    }
    if let Some(v) = c.get("reserved_pins") {
        let a = v
            .as_array()
            .ok_or("reserved_pins must be a list of pin numbers")?;
        for p in a {
            let n = p
                .as_u64()
                .filter(|n| *n < 16)
                .ok_or("each reserved pin must be 0 to 15")?;
            cfg.reserved_pins.push(n as u8);
        }
    }
    Ok(cfg)
}

pub struct Spec {
    pub name: &'static str,
    pub tier: Tier,
    pub desc: &'static str,
    pub props: &'static str,
    pub required: &'static [&'static str],
}

macro_rules! props {
    ($($rest:tt)*) => { concat!("{", $($rest)*, "}") };
}

/// Every tool of this instrument. Pins are numbered 0 to 7 for PA0..PA7 and 8 to 15 for PB0..PB7.
pub const SPECS: &[Spec] = &[
    Spec {
        name: "bench_fx2_info",
        tier: Tier::ReadOnly,
        desc: "FX2LP bench board: identity from GET_INFO (protocol version, firmware, capability flags, which pins may be driven, default maximum on-time and heartbeat lapse) and the owner's limits. Refuses a board that is not the bench type (the station image included). Changes nothing.",
        props: props!(r#""instrument":{"type":"string"}"#),
        required: &[],
    },
    Spec {
        name: "bench_fx2_gpio_read",
        tier: Tier::ReadOnly,
        desc: "FX2LP bench board: the level of every pin 0 to 15 (PA0..PA7, PB0..PB7) and which pins are currently outputs. Reading does not change a pin.",
        props: props!(r#""instrument":{"type":"string"}"#),
        required: &[],
    },
    Spec {
        name: "bench_fx2_gpio_write",
        tier: Tier::Full,
        desc: "FX2LP bench board, DRIVES A PIN: drives output `pin` (0 to 7, PA0..PA7, not a reserved pin) to `level` for `hold_ms` milliseconds (at most the config's max_on_ms), reads the pin back while held, then releases every output and verifies none is enabled. 3.3 V logic, a few mA per pin. `dry_run` returns the plan and sends nothing.",
        props: props!(r#""instrument":{"type":"string"},"pin":{"type":"integer","description":"output pin 0 to 7 (PA0..PA7)"},"level":{"type":"boolean","description":"true = high, false = low"},"hold_ms":{"type":"integer","description":"milliseconds the pin stays driven, 1 to the config's max_on_ms"},"dry_run":{"type":"boolean","description":"return the plan and send nothing"}"#),
        required: &["pin", "level", "hold_ms"],
    },
    Spec {
        name: "bench_fx2_safe_state",
        tier: Tier::ReadConfig,
        desc: "FX2LP bench board: releases every output to input (high impedance) and reads back that none is enabled. Safe at any time; use it first when anything went wrong. If the board does not confirm, the answer says what to do by hand.",
        props: props!(r#""instrument":{"type":"string"}"#),
        required: &[],
    },
    Spec {
        name: "bench_fx2_i2c_scan",
        tier: Tier::ReadConfig,
        desc: "FX2LP bench board I2C master (the chip's I2C pins, which need pull-ups): lists the 7-bit addresses 0x08 to 0x77 that acknowledge an empty write. `speed_khz` 100 (default) or 400.",
        props: props!(r#""instrument":{"type":"string"},"speed_khz":{"type":"integer","description":"bus speed, 100 (default) or 400"}"#),
        required: &[],
    },
    Spec {
        name: "bench_fx2_i2c_read",
        tier: Tier::ReadConfig,
        desc: "FX2LP bench board I2C master: reads `count` bytes (1 to 32) from 7-bit address `addr`, first writing the register byte `reg` with a repeated start when `reg` is given. A device that does not acknowledge is an error naming the address.",
        props: props!(r#""instrument":{"type":"string"},"addr":{"type":"integer","description":"7-bit address 8 to 119"},"reg":{"type":"integer","description":"optional register byte 0 to 255 written before the read"},"count":{"type":"integer","description":"bytes to read, 1 to 32"},"speed_khz":{"type":"integer","description":"100 (default) or 400"}"#),
        required: &["addr", "count"],
    },
    Spec {
        name: "bench_fx2_i2c_write",
        tier: Tier::Full,
        desc: "FX2LP bench board I2C master, WRITES A DEVICE: sends `data_hex` (1 to 32 bytes; the first byte is usually a register) to 7-bit address `addr` and stops. Changes whatever is at that address. `dry_run` returns the plan and sends nothing.",
        props: props!(r#""instrument":{"type":"string"},"addr":{"type":"integer","description":"7-bit address 8 to 119"},"data_hex":{"type":"string","description":"1 to 32 bytes as hex"},"speed_khz":{"type":"integer","description":"100 (default) or 400"},"dry_run":{"type":"boolean","description":"return the plan and send nothing"}"#),
        required: &["addr", "data_hex"],
    },
    Spec {
        name: "bench_fx2_spi_transfer",
        tier: Tier::Full,
        desc: "FX2LP bench board bit-banged SPI master, DRIVES THREE PINS: clocks `data_hex` (1 to 32 bytes, most significant bit first) out on `mosi` while sampling `miso`, with chip select `cs` low (active low) for the transfer. `sck`, `mosi` and `cs` are output pins 0 to 7 and distinct, not reserved; `miso` is any pin 0 to 15. `mode` 0 to 3 (default 0); `half_period_us` 1 to 1000 (default 10). Pins are released afterwards and verified. `dry_run` returns the plan and sends nothing.",
        props: props!(r#""instrument":{"type":"string"},"sck":{"type":"integer","description":"clock output pin 0 to 7"},"mosi":{"type":"integer","description":"data output pin 0 to 7"},"miso":{"type":"integer","description":"data input pin 0 to 15"},"cs":{"type":"integer","description":"chip select output pin 0 to 7, active low"},"data_hex":{"type":"string","description":"1 to 32 bytes as hex"},"mode":{"type":"integer","description":"SPI mode 0 to 3, default 0"},"half_period_us":{"type":"integer","description":"1 to 1000, default 10"},"dry_run":{"type":"boolean","description":"return the plan and send nothing"}"#),
        required: &["sck", "mosi", "miso", "cs", "data_hex"],
    },
    Spec {
        name: "bench_fx2_capture",
        tier: Tier::ReadConfig,
        desc: "FX2LP bench board logic capture of PB0..PB7 (inputs only): `rate_hz` one of 10000, 100000, 500000, 1000000, 2000000, 5000000, 12000000, 24000000 (default 1000000); `samples` 1 to 4096 (default 1024); an optional trigger (`trigger_mask`, `trigger_value`: start when the masked pins equal the value). Returns the samples as hex (one byte per sample, bit n = PBn), the duration and the number of changes per channel.",
        props: props!(r#""instrument":{"type":"string"},"rate_hz":{"type":"integer","description":"sample rate, one of the listed values; default 1000000"},"samples":{"type":"integer","description":"1 to 4096, default 1024"},"trigger_mask":{"type":"integer","description":"pins that take part in the trigger, 0 to 255; 0 (default) starts at once"},"trigger_value":{"type":"integer","description":"level the masked pins must show, 0 to 255"}"#),
        required: &[],
    },
    Spec {
        name: "bench_fx2_pulse",
        tier: Tier::Full,
        desc: "FX2LP bench board, DRIVES A PIN: `count` pulses (1 to 1000, default 1) on output `pin` (0 to 7, not reserved), each `width_us` microseconds at the active level (`active_high`, default true) then `gap_us` at the other level, timed by the board's timers (keying patterns, PTT lead and lag). `width_us` is at most max_on_ms times 1000; the whole train at most 10 s. Pins are released afterwards and verified. `dry_run` returns the plan and sends nothing.",
        props: props!(r#""instrument":{"type":"string"},"pin":{"type":"integer","description":"output pin 0 to 7"},"width_us":{"type":"integer","description":"pulse width, 10 to max_on_ms*1000"},"gap_us":{"type":"integer","description":"gap after each pulse, 10 to 1000000; default equal to width_us"},"count":{"type":"integer","description":"pulses, 1 to 1000, default 1"},"active_high":{"type":"boolean","description":"default true"},"dry_run":{"type":"boolean","description":"return the plan and send nothing"}"#),
        required: &["pin", "width_us"],
    },
    Spec {
        name: "bench_fx2_frequency",
        tier: Tier::ReadOnly,
        desc: "FX2LP bench board frequency counter on input `pin` (0 to 15): counts rising edges for `gate_ms` (10 to 2000, default 100) and returns the edge count and the frequency in hertz. The firmware polls the pin, so it counts reliably only below 100 kHz (design figure, not measured).",
        props: props!(r#""instrument":{"type":"string"},"pin":{"type":"integer","description":"input pin 0 to 15"},"gate_ms":{"type":"integer","description":"10 to 2000, default 100"}"#),
        required: &["pin"],
    },
    Spec {
        name: "bench_fx2_self_test",
        tier: Tier::ReadConfig,
        desc: "FX2LP bench board self test: the board checks its RAM, timers, port logic and I2C controller with nothing wired and reports which checks failed. Drives no pin.",
        props: props!(r#""instrument":{"type":"string"}"#),
        required: &[],
    },
];

fn instrument<'a>(insts: &'a [Instrument], args: &Value) -> Result<&'a Instrument, String> {
    // [@ANCHOR: fx2_instrument]
    let ours: Vec<&Instrument> = insts.iter().filter(|i| i.kind == Kind::Fx2).collect();
    if let Some(n) = args.get("instrument").and_then(|n| n.as_str()) {
        return ours
            .iter()
            .copied()
            .find(|i| i.name == n)
            .ok_or_else(|| format!("no fx2 instrument named {n:?}"));
    }
    match ours.as_slice() {
        [one] => Ok(one),
        [] => Err("no fx2 instrument is configured".into()),
        many => Err(format!(
            "name the instrument: {}",
            many.iter()
                .map(|i| i.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

/// The tools to list: an entry of `SPECS` appears only when an fx2 instrument is configured at or above its tier.
pub fn tool_defs(insts: &[Instrument]) -> Vec<Tool> {
    SPECS
        .iter()
        .filter(|s| insts.iter().any(|i| i.kind == Kind::Fx2 && i.tier >= s.tier))
        .map(|s| {
            let schema = json!({"type": "object", "properties": serde_json::from_str::<Value>(s.props).unwrap(), "required": s.required});
            let Value::Object(schema) = schema else { unreachable!() };
            Tool::new(s.name, format!("[{:?}] {}", s.tier, s.desc), Arc::new(schema))
        })
        .collect()
}

/// An integer argument, present (or defaulted) and in `lo..=hi`; the error names the range and where it comes from.
fn int(
    args: &Value,
    key: &str,
    default: Option<i64>,
    lo: i64,
    hi: i64,
    why: &str,
) -> Result<i64, String> {
    // [@ANCHOR: fx2_int_arg]
    let v = match args.get(key) {
        None | Some(Value::Null) => default.ok_or_else(|| format!("{key} is required"))?,
        Some(v) => v
            .as_i64()
            .ok_or_else(|| format!("{key} must be a whole number"))?,
    };
    if (lo..=hi).contains(&v) {
        Ok(v)
    } else {
        Err(format!("{key} {v} is outside {lo}..={hi} ({why})"))
    }
}

/// A boolean argument that may be absent (the default) but must not be anything else.
fn flag(args: &Value, key: &str, default: bool) -> Result<bool, String> {
    // [@ANCHOR: fx2_flag]
    match args.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(format!("{key} must be true or false")),
    }
}

/// Hex text to bytes, 1 to `MAX_XFER` of them.
fn hex_bytes(args: &Value, key: &str) -> Result<Vec<u8>, String> {
    // [@ANCHOR: fx2_hex_arg]
    let s = args
        .get(key)
        .and_then(|v| v.as_str())
        .ok_or_else(|| format!("{key} is required (hex text)"))?;
    let clean: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    if clean.is_empty() || !clean.len().is_multiple_of(2) || !clean.is_ascii() {
        return Err(format!("{key} must be an even number of hex digits"));
    }
    let v: Result<Vec<u8>, _> = (0..clean.len() / 2)
        .map(|i| u8::from_str_radix(&clean[2 * i..2 * i + 2], 16))
        .collect();
    let v = v.map_err(|_| format!("{key} must be hex digits only"))?;
    if v.len() > MAX_XFER {
        return Err(format!(
            "{key} is {} bytes, at most {MAX_XFER} per call (the board's buffer)",
            v.len()
        ));
    }
    Ok(v)
}

fn to_hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// The text to end a link failure with: the next step, in order. No value from before the failure is reused.
fn next_step(what: &str) -> String {
    format!(
        "{what}. Next: check the USB cable and call bench_fx2_info; if the board stays silent, reset it (bench_usb_reset) or power-cycle its hub port (bench_usb_port_power on a port the owner marked), else unplug and replug it. No value from before this failure has been used."
    )
}

/// How a call reaches the board. Production opens the USB device; tests pass a connector to the simulator.
pub type Connector = dyn Fn(&Instrument) -> Result<Box<dyn Fx2Link>, String>;

/// An open board: the link, its GET_INFO and the owner's config.
struct Board<'a> {
    link: Box<dyn Fx2Link>,
    info: Info,
    inst: &'a Instrument,
}

fn open<'a>(connect: &Connector, inst: &'a Instrument) -> Result<Board<'a>, String> {
    // [@ANCHOR: fx2_open]
    let mut link = connect(inst)?;
    let mut last = String::new();
    let mut raw = None;
    for _ in 0..READ_TRIES {
        match link.control_in(REQ_GET_INFO, 0, 0, 64) {
            Ok(r) => {
                raw = Some(r);
                break;
            }
            Err(e) => last = format!("{e:?}"),
        }
    }
    let raw =
        raw.ok_or_else(|| next_step(&format!("GET_INFO failed {READ_TRIES} times ({last})")))?;
    let info =
        parse_info(&raw).map_err(|e| format!("{e}. Nothing else was sent to the device."))?;
    if info.devtype == DEVTYPE_STATION_IO {
        return Err("this is the station I/O image (device type 0x0001, the relay's), which bench_mcp never uses. Nothing else was sent to it. Next: load the bench image (hardware/fx2_bench) or configure a different board.".into());
    }
    if info.devtype != DEVTYPE_BENCH {
        return Err(format!(
            "device type 0x{:04x} is not the bench instrument (0x0002). Nothing else was sent to it.",
            info.devtype
        ));
    }
    let need = CAP_HW_TIMEOUT | CAP_HEARTBEAT | CAP_SAFE_ON_RESET;
    if info.caps & need != need {
        return Err("the board does not report a hardware on-time limit, a heartbeat and release on USB reset; the bench image always has them, so this is not the image the driver expects. Nothing else was sent to it.".into());
    }
    Ok(Board { link, info, inst })
}

impl Board<'_> {
    fn cfg(&self) -> &Config {
        &self.inst.fx2
    }
    fn need(&self, cap: u32, what: &str) -> Result<(), String> {
        // [@ANCHOR: fx2_need_cap]
        if self.info.caps & cap == cap {
            Ok(())
        } else {
            Err(format!(
                "this image does not report the {what} capability (GET_INFO flags 0x{:x})",
                self.info.caps
            ))
        }
    }
    /// A read request, repeated up to `READ_TRIES` times (repeating a read changes nothing).
    fn read(&mut self, req: u8, value: u16, index: u16, len: usize) -> Result<Vec<u8>, String> {
        // [@ANCHOR: fx2_read]
        let mut last = String::new();
        for _ in 0..READ_TRIES {
            match self.link.control_in(req, value, index, len) {
                Ok(r) => return Ok(r),
                Err(LinkError::Stall) => {
                    return Err(format!(
                        "request 0x{req:02x} was refused by the board (STALL)"
                    ))
                }
                Err(LinkError::Io(e)) => last = e,
            }
        }
        Err(next_step(&format!(
            "request 0x{req:02x}: {last} after {READ_TRIES} tries"
        )))
    }
    /// A request that changes the board: sent once, never repeated blind.
    fn send(&mut self, req: u8, value: u16, index: u16, data: &[u8]) -> Result<(), String> {
        // [@ANCHOR: fx2_send]
        match self.link.control_out(req, value, index, data) {
            Ok(()) => Ok(()),
            Err(LinkError::Stall) => Err(format!(
                "request 0x{req:02x} was refused by the board (STALL)"
            )),
            Err(LinkError::Io(e)) => Err(next_step(&format!("request 0x{req:02x}: {e}"))),
        }
    }
    /// Pin states: (output-enable mask, level of every pin).
    fn pins(&mut self) -> Result<(u16, u16), String> {
        // [@ANCHOR: fx2_pins]
        let b = self.read(REQ_PIN_GET, 0, 0, 4)?;
        if b.len() < 4 {
            return Err(next_step("PIN_GET answered fewer than 4 bytes"));
        }
        Ok((
            u16::from_le_bytes([b[0], b[1]]),
            u16::from_le_bytes([b[2], b[3]]),
        ))
    }
    /// Releases every output and reads back that none is enabled. Ok only when the board itself says so.
    fn release(&mut self) -> Result<(), String> {
        // [@ANCHOR: fx2_release]
        let mut last = String::new();
        for _ in 0..3 {
            if let Err(e) = self.send(REQ_RELEASE_ALL, 0, 0, &[]) {
                last = e;
                continue;
            }
            match self.pins() {
                Ok((0, _)) => return Ok(()),
                Ok((oe, _)) => last = format!("outputs 0x{oe:04x} are still enabled"),
                Err(e) => last = e,
            }
        }
        Err(format!(
            "SAFE STATE NOT CONFIRMED: an output may still be driven ({last}). Do this now: unplug the board's USB cable (it releases every pin on power loss), then tell the owner. Do not use the board again until the owner has looked at it."
        ))
    }
    /// Enables output `pin` with the on-time limit the firmware requires.
    fn make_output(&mut self, pin: u8, on_ms: u16) -> Result<(), String> {
        // [@ANCHOR: fx2_make_output]
        self.send(REQ_PIN_CONFIG, pin as u16, 1, &on_ms.to_le_bytes())
    }
    /// An output pin 0 to 7 that the board may drive and the owner has not reserved.
    fn output_pin(&self, args: &Value, key: &str) -> Result<u8, String> {
        // [@ANCHOR: fx2_output_pin]
        let p = int(args, key, None, 0, 7, "output pins are PA0..PA7")? as u8;
        if self.info.drivable & (1 << p) == 0 {
            return Err(format!("{key} {p}: the board reports that pin cannot be driven (GET_INFO drivable mask 0x{:02x})", self.info.drivable));
        }
        self.not_reserved(p, key)?;
        Ok(p)
    }
    fn not_reserved(&self, p: u8, key: &str) -> Result<(), String> {
        // [@ANCHOR: fx2_not_reserved]
        if self.cfg().reserved_pins.contains(&p) {
            Err(format!("{key} {p} is in the config's reserved_pins; the owner keeps it out of reach of the tools"))
        } else {
            Ok(())
        }
    }
    /// Runs `body`, then always releases every output; the body's error and a failed release are both reported.
    fn guarded<T>(
        &mut self,
        body: impl FnOnce(&mut Self) -> Result<T, String>,
    ) -> Result<T, String> {
        // [@ANCHOR: fx2_guarded]
        let r = body(self);
        let off = self.release();
        match (r, off) {
            (Ok(v), Ok(())) => Ok(v),
            (Err(e), Ok(())) => Err(format!(
                "{e}. Every output was released and verified released."
            )),
            (_, Err(e)) => Err(e),
        }
    }
}

fn caps_list(caps: u32) -> Vec<&'static str> {
    // [@ANCHOR: fx2_caps_list]
    [
        (CAP_HW_TIMEOUT, "hw_timeout"),
        (CAP_HEARTBEAT, "heartbeat"),
        (CAP_SAFE_ON_RESET, "safe_on_reset"),
        (CAP_I2C, "i2c"),
        (CAP_SPI, "spi"),
        (CAP_CAPTURE, "capture"),
        (CAP_PULSE, "pulse"),
        (CAP_FREQ, "frequency"),
        (CAP_SELF_TEST, "self_test"),
    ]
    .iter()
    .filter(|(b, _)| caps & b != 0)
    .map(|(_, n)| *n)
    .collect()
}

fn info(connect: &Connector, inst: &Instrument) -> Result<Value, String> {
    // [@ANCHOR: fx2_info]
    let b = open(connect, inst)?;
    let i = &b.info;
    Ok(json!({
        "protocol": format!("{}.{}", i.major, i.minor),
        "device_type": i.devtype,
        "firmware": format!("{}.{}.{}", i.firmware.0, i.firmware.1, i.firmware.2),
        "board_map": i.board,
        "capabilities": caps_list(i.caps),
        "drivable_pins": (0..8).filter(|p| i.drivable & (1 << p) != 0).collect::<Vec<u8>>(),
        "default_max_on_ms": i.default_max_on_ms,
        "heartbeat_ms": i.heartbeat_ms,
        "limits": {"max_on_ms": b.cfg().max_on_ms, "reserved_pins": b.cfg().reserved_pins},
    }))
}

fn gpio_read(connect: &Connector, inst: &Instrument) -> Result<Value, String> {
    // [@ANCHOR: fx2_gpio_read]
    let mut b = open(connect, inst)?;
    let (oe, lv) = b.pins()?;
    Ok(json!({
        "levels": (0..16).map(|p| (lv >> p) & 1).collect::<Vec<u16>>(),
        "outputs": (0..16).filter(|p| oe & (1 << p) != 0).collect::<Vec<u8>>(),
        "levels_mask": lv,
    }))
}

fn gpio_write(connect: &Connector, inst: &Instrument, args: &Value) -> Result<Value, String> {
    // [@ANCHOR: fx2_gpio_write]
    let dry = flag(args, "dry_run", false)?;
    let level = flag(args, "level", false)?;
    if args.get("level").is_none() {
        return Err("level is required (true or false)".into());
    }
    let max = inst.fx2.max_on_ms as i64;
    let hold = int(
        args,
        "hold_ms",
        None,
        1,
        max,
        "the longest hold in the server's config",
    )? as u16;
    let mut b = open(connect, inst)?;
    let pin = b.output_pin(args, "pin")?;
    let plan = vec![
        format!("PIN_CONFIG pin {pin} output, maximum on-time {hold} ms"),
        format!("PIN_SET pin {pin} {}", if level { "high" } else { "low" }),
        format!("read the pins every {BEAT_MS} ms for {hold} ms (this keeps the heartbeat)"),
        "RELEASE_ALL, then PIN_GET must show no output enabled".to_string(),
    ];
    if dry {
        return Ok(
            json!({"dry_run": true, "sent": [], "would": plan, "note": "nothing was sent; every pin stays as it is"}),
        );
    }
    let seen = b.guarded(|b| {
        b.make_output(pin, hold)?;
        b.send(REQ_PIN_SET, pin as u16, level as u16, &[])?;
        let end = Instant::now() + Duration::from_millis(hold as u64);
        let mut seen = Vec::new();
        loop {
            let (_, lv) = b.pins()?;
            seen.push((lv >> pin) & 1);
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            std::thread::sleep(left.min(Duration::from_millis(BEAT_MS)));
        }
        Ok(seen)
    })?;
    Ok(
        json!({"pin": pin, "level": level, "hold_ms": hold, "readback_levels": seen, "outputs": "released", "verified_released": true}),
    )
}

fn safe_state(connect: &Connector, inst: &Instrument) -> Result<Value, String> {
    // [@ANCHOR: fx2_safe_state]
    let mut b = open(connect, inst)?;
    b.release()?;
    Ok(json!({"outputs": "released", "verified": true}))
}

fn speed(args: &Value) -> Result<u16, String> {
    // [@ANCHOR: fx2_speed]
    match int(
        args,
        "speed_khz",
        Some(100),
        100,
        400,
        "the bus speeds are 100 and 400",
    )? {
        100 => Ok(0),
        400 => Ok(1),
        n => Err(format!("speed_khz {n} must be 100 or 400")),
    }
}

fn addr7(args: &Value) -> Result<u8, String> {
    // [@ANCHOR: fx2_addr7]
    Ok(int(
        args,
        "addr",
        None,
        0x08,
        0x77,
        "7-bit I2C addresses 0x08 to 0x77",
    )? as u8)
}

fn i2c_scan(connect: &Connector, inst: &Instrument, args: &Value) -> Result<Value, String> {
    // [@ANCHOR: fx2_i2c_scan]
    let sp = speed(args)?;
    let mut b = open(connect, inst)?;
    b.need(CAP_I2C, "i2c")?;
    b.send(REQ_I2C_SPEED, 0, sp, &[])?;
    let mut found = Vec::new();
    for a in 0x08u16..=0x77 {
        match b.link.control_out(REQ_I2C_WRITE, a, 0, &[]) {
            Ok(()) => found.push(a),
            Err(LinkError::Stall) => {}
            Err(LinkError::Io(e)) => {
                return Err(next_step(&format!("I2C scan stopped at 0x{a:02x}: {e}")))
            }
        }
    }
    Ok(
        json!({"addresses": found, "addresses_hex": found.iter().map(|a| format!("0x{a:02x}")).collect::<Vec<_>>(), "speed_khz": if sp == 1 { 400 } else { 100 }}),
    )
}

fn i2c_read(connect: &Connector, inst: &Instrument, args: &Value) -> Result<Value, String> {
    // [@ANCHOR: fx2_i2c_read]
    let a = addr7(args)?;
    let count = int(
        args,
        "count",
        None,
        1,
        MAX_XFER as i64,
        "the board's buffer",
    )? as u16;
    let reg = match args.get("reg") {
        None | Some(Value::Null) => None,
        Some(_) => Some(int(args, "reg", None, 0, 255, "one register byte")? as u8),
    };
    let sp = speed(args)?;
    let mut b = open(connect, inst)?;
    b.need(CAP_I2C, "i2c")?;
    b.send(REQ_I2C_SPEED, 0, sp, &[])?;
    let nack = |e: String| {
        format!("{e}; no device acknowledged address 0x{a:02x}. Next: check the wiring, the pull-ups and bench_fx2_i2c_scan")
    };
    if let Some(r) = reg {
        b.send(REQ_I2C_WRITE, a as u16, 1, &[r]).map_err(nack)?;
    }
    let d = b
        .read(REQ_I2C_READ, a as u16 | (count << 8), 0, count as usize)
        .map_err(nack)?;
    if d.len() != count as usize {
        return Err(next_step(&format!(
            "I2C read returned {} of {count} bytes",
            d.len()
        )));
    }
    Ok(json!({"addr": a, "reg": reg, "data_hex": to_hex(&d), "bytes": d.len()}))
}

fn i2c_write(connect: &Connector, inst: &Instrument, args: &Value) -> Result<Value, String> {
    // [@ANCHOR: fx2_i2c_write]
    let a = addr7(args)?;
    let data = hex_bytes(args, "data_hex")?;
    let sp = speed(args)?;
    let dry = flag(args, "dry_run", false)?;
    let plan = vec![
        format!("I2C_SPEED {}", if sp == 1 { 400 } else { 100 }),
        format!("I2C_WRITE address 0x{a:02x}: {} then stop", to_hex(&data)),
    ];
    if dry {
        return Ok(json!({"dry_run": true, "sent": [], "would": plan, "note": "nothing was sent"}));
    }
    let mut b = open(connect, inst)?;
    b.need(CAP_I2C, "i2c")?;
    b.send(REQ_I2C_SPEED, 0, sp, &[])?;
    b.send(REQ_I2C_WRITE, a as u16, 0, &data)
        .map_err(|e| format!("{e}; no device acknowledged address 0x{a:02x}"))?;
    Ok(json!({"addr": a, "written_hex": to_hex(&data), "bytes": data.len(), "acknowledged": true}))
}

fn spi_transfer(connect: &Connector, inst: &Instrument, args: &Value) -> Result<Value, String> {
    // [@ANCHOR: fx2_spi_transfer]
    let data = hex_bytes(args, "data_hex")?;
    let mode = int(args, "mode", Some(0), 0, 3, "SPI modes 0 to 3")? as u8;
    let half = int(
        args,
        "half_period_us",
        Some(10),
        1,
        1000,
        "the board's bit-bang timer",
    )? as u16;
    let dry = flag(args, "dry_run", false)?;
    let miso = int(args, "miso", None, 0, 15, "any pin may be read")? as u8;
    let mut b = open(connect, inst)?;
    b.need(CAP_SPI, "spi")?;
    let (sck, mosi, cs) = (
        b.output_pin(args, "sck")?,
        b.output_pin(args, "mosi")?,
        b.output_pin(args, "cs")?,
    );
    if sck == mosi || sck == cs || mosi == cs || [sck, mosi, cs].contains(&miso) {
        return Err("sck, mosi, cs and miso must be four different pins".into());
    }
    let on_ms = inst.fx2.max_on_ms;
    let mut cfg = vec![sck, mosi, miso, cs, mode];
    cfg.extend_from_slice(&half.to_le_bytes());
    let plan = vec![
        format!("PIN_CONFIG sck {sck}, mosi {mosi}, cs {cs} as outputs, maximum on-time {on_ms} ms each"),
        format!("SPI_CONFIG miso {miso}, mode {mode}, half period {half} us"),
        format!("SPI_XFER {} bytes, SPI_RESULT", data.len()),
        "RELEASE_ALL, then PIN_GET must show no output enabled".to_string(),
    ];
    if dry {
        return Ok(
            json!({"dry_run": true, "sent": [], "would": plan, "note": "nothing was sent; every pin stays as it is"}),
        );
    }
    let rx = b.guarded(|b| {
        for p in [sck, mosi, cs] {
            b.make_output(p, on_ms)?;
        }
        b.send(REQ_SPI_CONFIG, 0, 0, &cfg)?;
        b.send(REQ_SPI_XFER, 0, 0, &data)?;
        let rx = b.read(REQ_SPI_RESULT, 0, 0, data.len())?;
        if rx.len() != data.len() {
            return Err(format!("SPI returned {} of {} bytes", rx.len(), data.len()));
        }
        Ok(rx)
    })?;
    Ok(
        json!({"tx_hex": to_hex(&data), "rx_hex": to_hex(&rx), "bytes": data.len(), "mode": mode, "half_period_us": half}),
    )
}

fn capture(connect: &Connector, inst: &Instrument, args: &Value) -> Result<Value, String> {
    // [@ANCHOR: fx2_capture]
    let rate = int(args, "rate_hz", Some(1_000_000), 1, i64::MAX, "")? as u32;
    let code = CAPTURE_RATES_HZ
        .iter()
        .position(|r| *r == rate)
        .ok_or_else(|| {
            format!("rate_hz {rate} is not a supported rate; use one of {CAPTURE_RATES_HZ:?}")
        })?;
    let n = int(
        args,
        "samples",
        Some(1024),
        1,
        CAPTURE_MAX_SAMPLES as i64,
        "the board's capture buffer",
    )? as u16;
    let mask = int(args, "trigger_mask", Some(0), 0, 255, "eight capture pins")? as u8;
    let val = int(args, "trigger_value", Some(0), 0, 255, "eight capture pins")? as u8;
    let mut b = open(connect, inst)?;
    b.need(CAP_CAPTURE, "capture")?;
    let mut start = vec![code as u8];
    start.extend_from_slice(&n.to_le_bytes());
    start.extend_from_slice(&[mask, val & mask]);
    b.send(REQ_CAPTURE_START, 0, 0, &start)?;
    let mut count = None;
    for _ in 0..40 {
        let s = b.read(REQ_CAPTURE_STATUS, 0, 0, 3)?;
        if s.len() == 3 && s[0] == 1 {
            count = Some(u16::from_le_bytes([s[1], s[2]]) as usize);
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let count = count.ok_or("the capture did not finish in 2 s (a trigger that never came?). Next: capture again without a trigger, or check the signal on PB0..PB7")?;
    let mut data = Vec::with_capacity(count);
    while data.len() < count {
        let chunk = b.read(
            REQ_CAPTURE_READ,
            data.len() as u16,
            0,
            (count - data.len()).min(64),
        )?;
        if chunk.is_empty() {
            return Err(next_step("capture read returned no bytes"));
        }
        data.extend_from_slice(&chunk);
    }
    let edges: Vec<usize> = (0..8)
        .map(|c| {
            data.windows(2)
                .filter(|w| (w[0] ^ w[1]) >> c & 1 == 1)
                .count()
        })
        .collect();
    Ok(
        json!({"rate_hz": rate, "samples": data.len(), "duration_s": data.len() as f64 / rate as f64, "changes_per_channel": edges, "samples_hex": to_hex(&data)}),
    )
}

fn pulse(connect: &Connector, inst: &Instrument, args: &Value) -> Result<Value, String> {
    // [@ANCHOR: fx2_pulse]
    let dry = flag(args, "dry_run", false)?;
    let active = flag(args, "active_high", true)?;
    let max_us = inst.fx2.max_on_ms as i64 * 1000;
    let width = int(
        args,
        "width_us",
        None,
        10,
        max_us,
        "max_on_ms in the server's config",
    )? as u32;
    let gap = int(
        args,
        "gap_us",
        Some(width as i64),
        10,
        1_000_000,
        "one second",
    )? as u32;
    let count = int(args, "count", Some(1), 1, 1000, "pulses per call")? as u16;
    let total_us = count as u64 * (width as u64 + gap as u64);
    if total_us > 10_000_000 {
        return Err(format!(
            "the train lasts {total_us} us, more than the 10 s limit of one call"
        ));
    }
    let mut b = open(connect, inst)?;
    b.need(CAP_PULSE, "pulse")?;
    let pin = b.output_pin(args, "pin")?;
    let mut req = vec![pin, active as u8];
    req.extend_from_slice(&width.to_le_bytes());
    req.extend_from_slice(&gap.to_le_bytes());
    req.extend_from_slice(&count.to_le_bytes());
    let plan = vec![
        format!(
            "PIN_CONFIG pin {pin} output, maximum on-time {} ms",
            inst.fx2.max_on_ms
        ),
        format!(
            "PULSE pin {pin}: {count} x {width} us {} then {gap} us, {total_us} us in all",
            if active { "high" } else { "low" }
        ),
        "poll PULSE_STATUS until done".to_string(),
        "RELEASE_ALL, then PIN_GET must show no output enabled".to_string(),
    ];
    if dry {
        return Ok(
            json!({"dry_run": true, "sent": [], "would": plan, "note": "nothing was sent; every pin stays as it is"}),
        );
    }
    let on_ms = inst.fx2.max_on_ms;
    b.guarded(|b| {
        b.make_output(pin, on_ms)?;
        b.send(REQ_PULSE, 0, 0, &req)?;
        let end = Instant::now() + Duration::from_micros(total_us) + Duration::from_secs(1);
        loop {
            let s = b.read(REQ_PULSE_STATUS, 0, 0, 1)?;
            if s.first() == Some(&0) {
                return Ok(());
            }
            if Instant::now() > end {
                return Err("the pulse train did not finish within its length plus 1 s".to_string());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    })?;
    Ok(
        json!({"pin": pin, "pulses": count, "width_us": width, "gap_us": gap, "active_high": active, "train_us": total_us, "outputs": "released", "verified_released": true}),
    )
}

fn frequency(connect: &Connector, inst: &Instrument, args: &Value) -> Result<Value, String> {
    // [@ANCHOR: fx2_frequency]
    let pin = int(args, "pin", None, 0, 15, "pins 0 to 15")? as u8;
    let gate = int(
        args,
        "gate_ms",
        Some(100),
        10,
        2000,
        "the board's gate timer",
    )? as u16;
    let mut b = open(connect, inst)?;
    b.need(CAP_FREQ, "frequency")?;
    let mut req = vec![pin];
    req.extend_from_slice(&gate.to_le_bytes());
    b.send(REQ_FREQ_START, 0, 0, &req)?;
    std::thread::sleep(Duration::from_millis(gate as u64 + 10));
    let r = b.read(REQ_FREQ_RESULT, 0, 0, 4)?;
    if r.len() != 4 {
        return Err(next_step("FREQ_RESULT answered fewer than 4 bytes"));
    }
    let edges = u32::from_le_bytes([r[0], r[1], r[2], r[3]]);
    let hz = edges as f64 * 1000.0 / gate as f64;
    Ok(
        json!({"pin": pin, "gate_ms": gate, "edges": edges, "frequency_hz": hz, "above_design_limit": hz > 100_000.0}),
    )
}

fn self_test(connect: &Connector, inst: &Instrument) -> Result<Value, String> {
    // [@ANCHOR: fx2_self_test]
    let mut b = open(connect, inst)?;
    b.need(CAP_SELF_TEST, "self_test")?;
    let r = b.read(REQ_SELF_TEST, 0, 0, 1)?;
    let mask = *r
        .first()
        .ok_or_else(|| next_step("SELF_TEST answered nothing"))?;
    let names = ["ram", "timers", "port_logic", "i2c_controller"];
    Ok(
        json!({"failed_mask": mask, "checks": names.iter().enumerate().map(|(i, n)| json!({"name": n, "failed": mask >> i & 1 == 1})).collect::<Vec<_>>()}),
    )
}

pub fn call(insts: &[Instrument], name: &str, args: &Value) -> Result<Value, String> {
    call_with(&usb::open_usb, insts, name, args)
}

/// `call` with the way to reach the board given, so the tests run the whole path (tier check, argument checks, the
/// protocol) against the simulator.
pub fn call_with(
    connect: &Connector,
    insts: &[Instrument],
    name: &str,
    args: &Value,
) -> Result<Value, String> {
    // [@ANCHOR: fx2_call_with]
    let spec = SPECS
        .iter()
        .find(|s| s.name == name)
        .ok_or_else(|| format!("unknown tool {name}"))?;
    let inst = instrument(insts, args)?;
    if inst.tier < spec.tier {
        return Err(format!(
            "{name} needs tier {:?}; {:?} is configured at {:?}",
            spec.tier, inst.name, inst.tier
        ));
    }
    match name {
        "bench_fx2_info" => info(connect, inst),
        "bench_fx2_gpio_read" => gpio_read(connect, inst),
        "bench_fx2_gpio_write" => gpio_write(connect, inst, args),
        "bench_fx2_safe_state" => safe_state(connect, inst),
        "bench_fx2_i2c_scan" => i2c_scan(connect, inst, args),
        "bench_fx2_i2c_read" => i2c_read(connect, inst, args),
        "bench_fx2_i2c_write" => i2c_write(connect, inst, args),
        "bench_fx2_spi_transfer" => spi_transfer(connect, inst, args),
        "bench_fx2_capture" => capture(connect, inst, args),
        "bench_fx2_pulse" => pulse(connect, inst, args),
        "bench_fx2_frequency" => frequency(connect, inst, args),
        "bench_fx2_self_test" => self_test(connect, inst),
        _ => Err(format!("{name} does not apply to {:?}", inst.name)),
    }
}
