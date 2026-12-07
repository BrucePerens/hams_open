// SPDX-License-Identifier: AGPL-3.0-or-later
//! WCH CH347 USB adapters (VID:PID 1a86:55da/55db/55dc/55dd/55de), for example the Waveshare "USB TO UART/I2C/SPI/JTAG" board.
//!
//! The chip shows a different set of functions for each USB product id, and the Waveshare board picks the id with a
//! two-position DIP switch before power-up. `bench_ch347_status` finds the adapter from the kernel's sysfs tree, says
//! which mode it is in and which functions that mode lacks. `bench_ch347_uart_transact` uses the chip's UARTs, which the
//! kernel exposes as standard CDC-ACM serial ports (no vendor driver, no out-of-tree module).
//!
//! Entry: `{"driver": "ch347", "tier": "read_config"}`. No other settings.

#[cfg(test)]
mod tests;
pub mod vendor;

use crate::config::{Instrument, Kind, Tier};
use crate::link::{Port, Serial};
use rmcp::model::Tool;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The vendor id of WCH (QinHeng).
const VID: u16 = 0x1a86;
/// The longest a read window may last, milliseconds.
const MAX_READ_MS: u64 = 5000;
/// The most bytes one call returns or sends.
const MAX_BYTES: usize = 65536;
/// The baud rates the kernel's termios offers (the chip itself goes to 9 Mbit/s).
const BAUDS: &[u32] = &[
    1200, 2400, 4800, 9600, 19200, 38400, 57600, 115200, 230400, 460800, 921600, 1_000_000,
    2_000_000, 3_000_000, 4_000_000,
];

/// One USB mode of the chip, from its product id, with the Waveshare board's switch position and header pins.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mode {
    pub pid: u16,
    /// The Waveshare board's mode name (silkscreen), or none for a chip without the board's switch.
    pub board: &'static str,
    /// The red DIP switch positions that select this mode.
    pub dip: &'static str,
    pub summary: &'static str,
    /// Which header each serial port (kernel order) is on.
    pub uart_headers: &'static [&'static str],
    pub spi_i2c: bool,
    pub jtag: bool,
}

/// The modes, from the Waveshare wiki (USB_TO_UART/I2C/SPI/JTAG): the silkscreen table M0..M3 and the PID each mode shows.
/// Headers (pin order as printed): UART0/UART1 `VCC CTS RTS / GND TXD RXD`; I2C `VCC SCL / GND SDA`;
/// SPI `VCC SDO SCK CS1 / GND SDI CS0 NC`; JTAG `VCC TDI TCK TRST / GND TDO TMS NC`.
pub const MODES: &[Mode] = &[
    Mode {
        pid: 0x55da,
        board: "M0",
        dip: "switch 1 OFF, switch 2 OFF",
        summary: "UART0 + UART1 (two CDC-ACM serial ports)",
        uart_headers: &["UART0", "UART1"],
        spi_i2c: false,
        jtag: false,
    },
    Mode {
        pid: 0x55db,
        board: "M1",
        dip: "switch 1 OFF, switch 2 ON",
        summary: "UART1 + I2C + SPI (serial port plus vendor interface)",
        uart_headers: &["UART1"],
        spi_i2c: true,
        jtag: false,
    },
    Mode {
        pid: 0x55dc,
        board: "M2",
        dip: "switch 1 ON, switch 2 OFF",
        summary: "UART1 + I2C + SPI through HID (no serial port, no driver)",
        uart_headers: &[],
        spi_i2c: false,
        jtag: false,
    },
    Mode {
        pid: 0x55dd,
        board: "M3",
        dip: "switch 1 ON, switch 2 ON",
        summary: "UART1 + JTAG (serial port plus vendor interface)",
        uart_headers: &["UART1"],
        spi_i2c: false,
        jtag: true,
    },
    Mode {
        pid: 0x55de,
        board: "CH347F",
        dip: "no switch (chip variant)",
        summary: "CH347F: UART, SPI, I2C and JTAG at once",
        uart_headers: &["UART0", "UART1"],
        spi_i2c: true,
        jtag: true,
    },
];

/// A function a caller may need from the adapter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Need {
    Uart,
    Uart2,
    I2cSpi,
    Jtag,
}

impl Need {
    fn parse(s: &str) -> Result<Need, String> {
        // [@ANCHOR: ch347_need_parse]
        match s {
            "uart" => Ok(Need::Uart),
            "uart2" => Ok(Need::Uart2),
            "i2c" | "spi" | "i2c_spi" => Ok(Need::I2cSpi),
            "jtag" => Ok(Need::Jtag),
            _ => Err("need must be uart, uart2, i2c, spi or jtag".into()),
        }
    }
    fn met_by(self, m: &Mode) -> bool {
        // [@ANCHOR: ch347_met_by]
        match self {
            Need::Uart => !m.uart_headers.is_empty(),
            Need::Uart2 => m.uart_headers.len() > 1,
            Need::I2cSpi => m.spi_i2c,
            Need::Jtag => m.jtag,
        }
    }
    /// The mode to ask for: the one the driver uses for this function.
    fn wanted(self) -> &'static Mode {
        // [@ANCHOR: ch347_wanted]
        let pid = match self {
            Need::Uart => 0x55da,
            Need::Uart2 => 0x55da,
            Need::I2cSpi => 0x55db,
            Need::Jtag => 0x55dd,
        };
        MODES.iter().find(|m| m.pid == pid).unwrap_or(&MODES[0])
    }
}

/// What to tell the operator when the current mode lacks a function: the switch positions, the replug, the re-check.
pub fn operator_instruction(need: Need, current: &Mode) -> String {
    // [@ANCHOR: ch347_operator_instruction]
    let w = need.wanted();
    format!(
        "Ask the operator to unplug the adapter's USB cable, set the red DIP switch to mode {} ({}; USB {VID:04x}:{:04x}, {}), and plug the cable back in: the board reads the switch only at power-up (Waveshare FAQ: disconnect, toggle, reconnect; there is no reset button). The adapter is now in mode {} ({}). Then call bench_ch347_status again; it re-detects the adapter and shows the new mode.",
        w.board, w.dip, w.pid, w.summary, current.board, current.summary
    )
}

/// A CH347 found on the USB tree.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    /// The device's place in the USB tree, for example `3-2`.
    pub usb_path: String,
    pub mode: Mode,
    /// Serial device names (`ttyACM0`), in interface order.
    pub ttys: Vec<String>,
    /// USB bus number and device address (from sysfs), for the libusb transport; 0 when unreadable.
    pub bus: u8,
    pub address: u8,
}

/// The two directories the driver reads, so the tests can use a fake tree.
pub struct Roots {
    pub sys_usb: PathBuf,
    pub dev: PathBuf,
}

/// The real `/sys/bus/usb/devices` and `/dev`.
pub fn real_roots() -> Roots {
    Roots {
        sys_usb: PathBuf::from("/sys/bus/usb/devices"),
        dev: PathBuf::from("/dev"),
    }
}

pub struct Spec {
    pub name: &'static str,
    pub tier: Tier,
    pub desc: &'static str,
    pub props: &'static str,
    pub required: &'static [&'static str],
}

/// Every tool of this driver.
pub const SPECS: &[Spec] = &[
    Spec {
        name: "bench_ch347_status",
        tier: Tier::ReadOnly,
        desc: "CH347 USB adapter (Waveshare USB TO UART/I2C/SPI/JTAG): finds it by VID:PID 1a86:55da..55de, says which mode it is in (the Waveshare red DIP switch sets it before power-up: M0 = switches 1,2 both OFF = 55da = two UARTs; M1 = switch 1 OFF, 2 ON = 55db = UART1+I2C+SPI; M2 = 1 ON, 2 OFF = 55dc = HID; M3 = both ON = 55dd = UART1+JTAG), its serial ports with the header each is on (UART0/UART1) and whether this user may open them, and for each function (UART, second UART, I2C+SPI, JTAG) whether the mode has it or the exact instruction to give the operator (switch positions, replug, call this tool again; it re-detects on every call). Reads sysfs only; sends nothing to the device. Full mode table and pinouts: manual instruments/ch347.",
        props: r#"{"instrument":{"type":"string"},"need":{"type":"string","description":"optional function you are about to use: uart, uart2, i2c, spi or jtag; the answer then carries ready and, if the mode lacks it, the operator instruction (switch positions, replug)"}}"#,
        required: &[],
    },
    Spec {
        name: "bench_ch347_uart_transact",
        tier: Tier::ReadConfig,
        desc: "CH347 UART: opens serial `port` (0 or 1, default 0; port 1 exists only in mode M0) at `baud` (default 115200, 8N1, no flow control), optionally writes `data_hex` (at most 65536 bytes), then collects what arrives for `read_ms` milliseconds (0 to 5000, default 200, at most `max_bytes`, default 4096). Returns tx_bytes, rx_hex and rx_text. With TX wired to RX it reads back what it sent. Never wired to a radio by this driver; the owner connects the target.",
        props: r#"{"instrument":{"type":"string"},"port":{"type":"integer","description":"0 or 1, default 0"},"baud":{"type":"integer","description":"1200 to 4000000 from the standard list, default 115200"},"data_hex":{"type":"string","description":"bytes to send, hex digits, default none"},"read_ms":{"type":"integer","description":"read window in ms, 0 to 5000, default 200"},"max_bytes":{"type":"integer","description":"most bytes to return, 1 to 65536, default 4096"}}"#,
        required: &[],
    },
    Spec {
        name: "bench_ch347_spi_transfer",
        tier: Tier::ReadConfig,
        desc: "CH347 SPI master (needs mode M1: switch 1 OFF, switch 2 ON, then replug; otherwise the answer is the operator instruction): chip select `cs` low, sends `tx_hex` (at most 4096 bytes), reads `rx_len` bytes (0 to 65536), chip select high again even on error. SPI `mode` 0 to 3 (default 0), `clock_div` 0 to 7 (default 4; higher is slower). SPI header pins: VCC SDO SCK CS1 / GND SDI CS0 NC. Example: JEDEC id of a flash chip is tx_hex 9f, rx_len 3. Never connect a radio.",
        props: r#"{"instrument":{"type":"string"},"tx_hex":{"type":"string","description":"bytes to send, hex, default none"},"rx_len":{"type":"integer","description":"bytes to read after sending, 0 to 65536, default 0"},"full_duplex":{"type":"boolean","description":"true: clock tx_hex out and return the bytes received at the same time (MISO), instead of send then read; no rx_len"},"cs":{"type":"integer","description":"chip select 0 or 1, default 0"},"mode":{"type":"integer","description":"SPI mode 0 to 3, default 0"},"clock_div":{"type":"integer","description":"clock divisor code 0 to 7, default 4"}}"#,
        required: &[],
    },
    Spec {
        name: "bench_ch347_i2c_scan",
        tier: Tier::ReadConfig,
        desc: "CH347 I2C master (needs mode M1: switch 1 OFF, switch 2 ON, then replug; otherwise the answer is the operator instruction): writes each address 0x08 to 0x77 with no data and lists the ones that acknowledge. `speed_hz` 20000, 100000 (default), 400000 or 750000. I2C header pins: VCC SCL / GND SDA. NOT yet verified on the unit.",
        props: r#"{"instrument":{"type":"string"},"speed_hz":{"type":"integer","description":"20000, 100000, 400000 or 750000; default 100000"}}"#,
        required: &[],
    },
    Spec {
        name: "bench_ch347_i2c_read",
        tier: Tier::ReadConfig,
        desc: "CH347 I2C: reads `n` bytes (1 to 30) from 7-bit `addr`. With `reg_hex` (at most 4 bytes) it first writes those bytes (a register pointer) and then reads. Needs mode M1 (see bench_ch347_status). NOT yet verified on the unit.",
        props: r#"{"instrument":{"type":"string"},"addr":{"type":"integer","description":"7-bit address 8 to 119"},"n":{"type":"integer","description":"bytes to read, 1 to 30"},"reg_hex":{"type":"string","description":"bytes written first, hex, default none"},"speed_hz":{"type":"integer","description":"default 100000"}}"#,
        required: &["addr", "n"],
    },
    Spec {
        name: "bench_ch347_i2c_write",
        tier: Tier::ReadConfig,
        desc: "CH347 I2C: writes `data_hex` (1 to 30 bytes) to 7-bit `addr` and reports whether it was acknowledged. Needs mode M1 (see bench_ch347_status). NOT yet verified on the unit.",
        props: r#"{"instrument":{"type":"string"},"addr":{"type":"integer","description":"7-bit address 8 to 119"},"data_hex":{"type":"string","description":"bytes to write, hex, 1 to 30 bytes"},"speed_hz":{"type":"integer","description":"default 100000"}}"#,
        required: &["addr", "data_hex"],
    },
];

fn instrument<'a>(insts: &'a [Instrument], args: &Value) -> Result<&'a Instrument, String> {
    // [@ANCHOR: ch347_instrument]
    let ours: Vec<&Instrument> = insts.iter().filter(|i| i.kind == Kind::Ch347).collect();
    if let Some(n) = args.get("instrument").and_then(|n| n.as_str()) {
        return ours
            .iter()
            .copied()
            .find(|i| i.name == n)
            .ok_or_else(|| format!("no ch347 instrument named {n:?}"));
    }
    match ours.as_slice() {
        [one] => Ok(one),
        [] => Err("no ch347 instrument is configured".into()),
        many => Err(format!(
            "name the instrument: {}",
            many.iter()
                .map(|i| i.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

/// The tools to list: each appears only when a ch347 instrument at or above its tier is configured.
pub fn tool_defs(insts: &[Instrument]) -> Vec<Tool> {
    // [@ANCHOR: ch347_tool_defs]
    SPECS
        .iter()
        .filter(|s| insts.iter().any(|i| i.kind == Kind::Ch347 && i.tier >= s.tier))
        .map(|s| {
            let schema = json!({"type": "object", "properties": serde_json::from_str::<Value>(s.props).unwrap_or_default(), "required": s.required});
            let Value::Object(schema) = schema else { unreachable!() };
            Tool::new(s.name, format!("[{:?}] {}", s.tier, s.desc), Arc::new(schema))
        })
        .collect()
}

fn read_trim(p: &Path) -> Option<String> {
    std::fs::read_to_string(p)
        .ok()
        .map(|s| s.trim().to_string())
}

/// Every CH347 on the USB tree, found from the product id in sysfs; the serial ports are the `tty/ttyACMn` of the device's interfaces.
pub fn detect(r: &Roots) -> Vec<Found> {
    // [@ANCHOR: ch347_detect]
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(&r.sys_usb) else {
        return out;
    };
    let mut dirs: Vec<PathBuf> = rd.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    dirs.sort();
    for d in dirs {
        let name = d
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();
        if name.contains(':') {
            continue;
        }
        let id = |f: &str| read_trim(&d.join(f)).and_then(|s| u16::from_str_radix(&s, 16).ok());
        let (Some(v), Some(p)) = (id("idVendor"), id("idProduct")) else {
            continue;
        };
        let Some(mode) = MODES.iter().find(|m| v == VID && m.pid == p) else {
            continue;
        };
        let mut ifaces: Vec<PathBuf> = std::fs::read_dir(&r.sys_usb)
            .into_iter()
            .flatten()
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with(&format!("{name}:")))
            })
            .collect();
        ifaces.sort();
        let mut ttys = Vec::new();
        for i in ifaces {
            if let Ok(t) = std::fs::read_dir(i.join("tty")) {
                let mut names: Vec<String> = t
                    .filter_map(|e| e.ok())
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect();
                names.sort();
                ttys.extend(names);
            }
        }
        let num = |f: &str| {
            read_trim(&d.join(f))
                .and_then(|s| s.parse::<u8>().ok())
                .unwrap_or(0)
        };
        let (bus, address) = (num("busnum"), num("devnum"));
        out.push(Found {
            usb_path: name,
            mode: *mode,
            ttys,
            bus,
            address,
        });
    }
    out
}

/// Whether this user can read and write a device node (what `open` will need).
fn accessible(p: &Path) -> bool {
    // [@ANCHOR: ch347_accessible]
    let Some(c) = p.to_str().and_then(|s| std::ffi::CString::new(s).ok()) else {
        return false;
    };
    // SAFETY: `c` is a valid NUL-terminated string for the duration of the call.
    unsafe { libc::access(c.as_ptr(), libc::R_OK | libc::W_OK) == 0 }
}

pub fn status(r: &Roots, args: &Value) -> Result<Value, String> {
    // [@ANCHOR: ch347_status]
    let need = match args.get("need") {
        None | Some(Value::Null) => None,
        Some(v) => Some(Need::parse(v.as_str().unwrap_or_default())?),
    };
    let found = detect(r);
    if found.is_empty() {
        return Err("no CH347 (USB 1a86:55da, 55db, 55dc, 55dd or 55de) is on the USB bus. Next: ask the operator to plug the adapter in; on the Waveshare board the red DIP switch must be set before connecting (the board reads it only at power-up; M0 both OFF for two UARTs, M1 switch 2 ON for I2C+SPI, M3 both ON for JTAG), then call bench_ch347_status again.".into());
    }
    let devices: Vec<Value> = found
        .iter()
        .map(|f| {
            let m = &f.mode;
            let ports: Vec<Value> = f
                .ttys
                .iter()
                .enumerate()
                .map(|(i, t)| {
                    let p = r.dev.join(t);
                    json!({"port": i, "header": m.uart_headers.get(i), "device": p.display().to_string(), "usable_by_this_user": accessible(&p)})
                })
                .collect();
            let fun = |have: bool, n: Need, what: &str| {
                if have {
                    json!({"available": true, "note": what})
                } else {
                    json!({"available": false, "operator_instruction": operator_instruction(n, m)})
                }
            };
            let mut d = json!({
                "usb_path": f.usb_path,
                "vid_pid": format!("{VID:04x}:{:04x}", m.pid),
                "mode": m.board,
                "mode_summary": m.summary,
                "dip_switch": m.dip,
                "uart_ports": ports,
                "functions": {
                    "uart": fun(Need::Uart.met_by(m), Need::Uart, "serial port(s) listed above"),
                    "uart_second_port": fun(Need::Uart2.met_by(m), Need::Uart2, "port 1 present"),
                    "i2c_spi": fun(Need::I2cSpi.met_by(m), Need::I2cSpi, "SPI and I2C tools: bench_ch347_spi_transfer, bench_ch347_i2c_scan, _read, _write"),
                    "jtag": fun(Need::Jtag.met_by(m), Need::Jtag, "vendor interface; the packaged openocd 0.12 has no ch347 adapter, so no JTAG tool exists yet"),
                },
            });
            if let Some(n) = need {
                d["need"] = json!({"function": format!("{n:?}"), "ready": n.met_by(m),
                    "operator_instruction": if n.met_by(m) { Value::Null } else { json!(operator_instruction(n, m)) }});
            }
            d
        })
        .collect();
    Ok(
        json!({"devices": devices, "note": "the switch is read at power-up only; every call re-reads the USB tree, so a status call after the operator replugs shows the new mode"}),
    )
}

/// A whole-number argument that may be absent (the default is used) but must be in range when present.
fn int(args: &Value, key: &str, default: u64, lo: u64, hi: u64) -> Result<u64, String> {
    // [@ANCHOR: ch347_int]
    match args.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => match v.as_u64() {
            Some(x) if (lo..=hi).contains(&x) => Ok(x),
            _ => Err(format!("{key} must be a whole number from {lo} to {hi}")),
        },
    }
}

/// Hex digits to bytes; an odd count, a non-hex character or more than `MAX_BYTES` is an error.
fn hex_bytes(s: &str) -> Result<Vec<u8>, String> {
    // [@ANCHOR: ch347_hex]
    let s: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    if !s.len().is_multiple_of(2) || !s.is_ascii() || s.len() / 2 > MAX_BYTES {
        return Err(format!(
            "data_hex must be an even number of hex digits, at most {MAX_BYTES} bytes"
        ));
    }
    (0..s.len())
        .step_by(2)
        .map(|i| {
            u8::from_str_radix(&s[i..i + 2], 16)
                .map_err(|_| "data_hex has a character that is not a hex digit".to_string())
        })
        .collect()
}

pub fn uart_transact(r: &Roots, args: &Value) -> Result<Value, String> {
    // [@ANCHOR: ch347_uart_transact]
    let port = int(args, "port", 0, 0, 1)? as usize;
    let baud = int(args, "baud", 115200, 1200, 4_000_000)? as u32;
    if !BAUDS.contains(&baud) {
        return Err(format!("baud {baud} is not one of {BAUDS:?}"));
    }
    let read_ms = int(args, "read_ms", 200, 0, MAX_READ_MS)?;
    let max_bytes = int(args, "max_bytes", 4096, 1, MAX_BYTES as u64)? as usize;
    let tx = match args.get("data_hex") {
        None | Some(Value::Null) => Vec::new(),
        Some(v) => hex_bytes(v.as_str().ok_or("data_hex must be a string")?)?,
    };
    let found = detect(r);
    let f =
        match found.as_slice() {
            [one] => one,
            [] => return Err("no CH347 on the USB bus. Next: call bench_ch347_status.".into()),
            _ => return Err(
                "more than one CH347 is plugged in; unplug one (the config has no way to pick yet)"
                    .into(),
            ),
        };
    let Some(tty) = f.ttys.get(port) else {
        return Err(format!(
            "this adapter is in mode {} ({}) and has {} serial port(s); port {port} does not exist. {}",
            f.mode.board,
            f.mode.summary,
            f.ttys.len(),
            if port == 1 { operator_instruction(Need::Uart2, &f.mode) } else { operator_instruction(Need::Uart, &f.mode) }
        ));
    };
    let path = r.dev.join(tty);
    if !accessible(&path) {
        return Err(format!(
            "{} is not readable and writable by this user. Next: install the udev rule daemons/bench_mcp/ch347/70-ch347-bench.rules (group plugdev) and replug the adapter.",
            path.display()
        ));
    }
    let mut s = Serial::open(&path.to_string_lossy(), baud)?;
    use std::io::{Read, Write};
    if !tx.is_empty() {
        s.write_all(&tx)
            .map_err(|e| format!("write to {}: {e}", path.display()))?;
        s.flush().ok();
    }
    let mut rx = Vec::new();
    let end = Instant::now() + Duration::from_millis(read_ms);
    let mut buf = [0u8; 4096];
    while rx.len() < max_bytes {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        s.set_timeout(left);
        match s.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => rx.extend_from_slice(&buf[..n.min(max_bytes - rx.len())]),
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => break,
            Err(e) => return Err(format!("read from {}: {e}", path.display())),
        }
    }
    Ok(json!({
        "device": path.display().to_string(), "port": port, "baud": baud,
        "tx_bytes": tx.len(), "rx_bytes": rx.len(),
        "rx_hex": rx.iter().map(|b| format!("{b:02x}")).collect::<String>(),
        "rx_text": String::from_utf8_lossy(&rx),
    }))
}

/// An argument the tool does not have is an error, never a silent no-op (a misspelt `tx_hex` once sent nothing).
fn unknown_args(spec: &Spec, args: &Value) -> Result<(), String> {
    // [@ANCHOR: ch347_unknown_args]
    let Some(o) = args.as_object() else {
        return Ok(());
    };
    let known: Value = serde_json::from_str(spec.props).unwrap_or_default();
    let bad: Vec<&String> = o
        .keys()
        .filter(|k| known.get(k.as_str()).is_none())
        .collect();
    if bad.is_empty() {
        return Ok(());
    }
    let names: Vec<&str> = known
        .as_object()
        .map(|m| m.keys().map(|k| k.as_str()).collect())
        .unwrap_or_default();
    Err(format!(
        "unknown argument(s) {bad:?} for {}; its arguments are {names:?}",
        spec.name
    ))
}

pub fn call(insts: &[Instrument], name: &str, args: &Value) -> Result<Value, String> {
    call_with(&real_roots(), &vendor::open_usb, insts, name, args)
}

/// The one adapter, in a mode that has SPI and I2C, with its vendor interface open; otherwise the operator instruction.
fn open_vendor(r: &Roots, ov: &vendor::OpenVendor) -> Result<Box<dyn vendor::Vendor>, String> {
    // [@ANCHOR: ch347_open_vendor]
    let found = detect(r);
    let f = match found.as_slice() {
        [one] => one,
        [] => return Err("no CH347 on the USB bus. Next: call bench_ch347_status.".into()),
        _ => return Err("more than one CH347 is plugged in; unplug one".into()),
    };
    if !Need::I2cSpi.met_by(&f.mode) {
        return Err(operator_instruction(Need::I2cSpi, &f.mode));
    }
    ov(f)
}

fn addr_arg(args: &Value) -> Result<u8, String> {
    // [@ANCHOR: ch347_addr_arg]
    Ok(int(args, "addr", 0, 8, 119).and_then(|a| {
        if args.get("addr").is_none() {
            Err("addr is required".into())
        } else {
            Ok(a)
        }
    })? as u8)
}

fn speed_arg(args: &Value) -> Result<u8, String> {
    // [@ANCHOR: ch347_speed_arg]
    vendor::i2c_speed_code(int(args, "speed_hz", 100_000, 1, 1_000_000)? as u32)
}

fn opt_hex(args: &Value, key: &str, max: usize) -> Result<Vec<u8>, String> {
    // [@ANCHOR: ch347_opt_hex]
    match args.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(v) => {
            let b = hex_bytes(v.as_str().ok_or(format!("{key} must be a string"))?)?;
            if b.len() > max {
                return Err(format!("{key} is at most {max} bytes"));
            }
            Ok(b)
        }
    }
}

fn spi(r: &Roots, ov: &vendor::OpenVendor, args: &Value) -> Result<Value, String> {
    // [@ANCHOR: ch347_spi]
    let cfg = vendor::SpiCfg {
        cs: int(args, "cs", 0, 0, 1)? as u8,
        mode: int(args, "mode", 0, 0, 3)? as u8,
        div: int(args, "clock_div", 4, 0, 7)? as u8,
    };
    let tx = opt_hex(args, "tx_hex", 4096)?;
    let rx_len = int(args, "rx_len", 0, 0, 65536)? as usize;
    let duplex = match args.get("full_duplex") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err("full_duplex must be true or false".into()),
    };
    if tx.is_empty() && rx_len == 0 {
        return Err(
            "nothing to do: give tx_hex (bytes to send) and/or rx_len (bytes to read)".into(),
        );
    }
    if duplex && (tx.is_empty() || rx_len != 0) {
        return Err("full_duplex needs tx_hex and no rx_len: it returns one received byte for each byte sent".into());
    }
    let mut v = open_vendor(r, ov)?;
    let rx = vendor::spi_transfer(v.as_mut(), &cfg, &tx, rx_len, duplex)?;
    Ok(
        json!({"tx_bytes": tx.len(), "rx_bytes": rx.len(), "rx_hex": hexs(&rx), "cs": cfg.cs, "mode": cfg.mode, "clock_div": cfg.div}),
    )
}

fn hexs(b: &[u8]) -> String {
    // [@ANCHOR: ch347_hexs]
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn i2c(r: &Roots, ov: &vendor::OpenVendor, name: &str, args: &Value) -> Result<Value, String> {
    // [@ANCHOR: ch347_i2c]
    let speed = speed_arg(args)?;
    match name {
        "bench_ch347_i2c_scan" => {
            let mut v = open_vendor(r, ov)?;
            let found = vendor::i2c_scan(v.as_mut(), speed)?;
            Ok(
                json!({"addresses": found, "addresses_hex": found.iter().map(|a| format!("0x{a:02x}")).collect::<Vec<_>>()}),
            )
        }
        "bench_ch347_i2c_read" => {
            let addr = addr_arg(args)?;
            let n = int(args, "n", 0, 1, 30)? as usize;
            if args.get("n").is_none() {
                return Err("n is required".into());
            }
            let reg = opt_hex(args, "reg_hex", 4)?;
            let mut v = open_vendor(r, ov)?;
            match vendor::i2c_read(v.as_mut(), speed, addr, &reg, n)? {
                Some(d) => {
                    Ok(json!({"acknowledged": true, "rx_hex": hexs(&d), "rx_bytes": d.len()}))
                }
                None => Ok(
                    json!({"acknowledged": false, "note": "no device acknowledged this address"}),
                ),
            }
        }
        _ => {
            let addr = addr_arg(args)?;
            let data = opt_hex(args, "data_hex", 30)?;
            if data.is_empty() {
                return Err("data_hex must have 1 to 30 bytes".into());
            }
            let mut v = open_vendor(r, ov)?;
            let ack = vendor::i2c_write(v.as_mut(), speed, addr, &data)?;
            Ok(json!({"acknowledged": ack, "tx_bytes": data.len()}))
        }
    }
}

/// `call` with the directories and the vendor-interface opener given, so the tests run the whole path against a fake tree, a pty and a simulated chip.
pub fn call_with(
    r: &Roots,
    ov: &vendor::OpenVendor,
    insts: &[Instrument],
    name: &str,
    args: &Value,
) -> Result<Value, String> {
    // [@ANCHOR: ch347_call_with]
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
    unknown_args(spec, args)?;
    // One adapter conversation at a time in this process (module tools are not serialized by the server).
    static BUSY: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _held = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    match name {
        "bench_ch347_status" => status(r, args),
        "bench_ch347_uart_transact" => uart_transact(r, args),
        "bench_ch347_spi_transfer" => spi(r, ov, args),
        "bench_ch347_i2c_scan" | "bench_ch347_i2c_read" | "bench_ch347_i2c_write" => {
            i2c(r, ov, name, args)
        }
        _ => Err(format!("{name} does not apply to {:?}", inst.name)),
    }
}
