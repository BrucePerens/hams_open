// SPDX-License-Identifier: AGPL-3.0-or-later
//! SPI and I2C on the CH347's vendor interface (modes M1 and CH347F), over libusb through `rusb`.
//!
//! The wire facts used here (bulk endpoints, command bytes, packet layout) are protocol facts, written from scratch.
//! The SPI facts were checked against the public description of flashrom's `ch347_spi` programmer (facts only, no code taken). The I2C stream
//! bytes follow the CH341-family stream convention and are NOT verified on hardware: see the manual page `instruments/ch347/spi-i2c`.
//!
//! `Vendor` is the seam: the real one is `UsbVendor`, the tests use a simulated chip.

use std::time::Duration;

/// Bulk OUT and IN endpoints of the vendor interface.
const EP_OUT: u8 = 0x06;
const EP_IN: u8 = 0x86;
/// Interface number of the vendor interface on the CH347T (mode M1); the CH347F uses 4.
const IFACE_T: u8 = 2;
const IFACE_F: u8 = 4;
const TIMEOUT: Duration = Duration::from_millis(1000);
/// One packet carries at most this many payload bytes after its 3-byte header.
const MAX_CHUNK: usize = 507;

/// A byte pipe to the vendor interface: one bulk write, one bulk read.
pub trait Vendor {
    fn write(&mut self, data: &[u8]) -> Result<(), String>;
    /// One bulk read of up to `max` bytes.
    fn read(&mut self, max: usize) -> Result<Vec<u8>, String>;
}

// [@ANCHOR: bench_mcp_struct_open_vendor]
/// A way to open the vendor interface of a found adapter (production: libusb; tests: a simulated chip).
pub type OpenVendor = dyn Fn(&super::Found) -> Result<Box<dyn Vendor>, String>;

// [@ANCHOR: bench_mcp_struct_usb_vendor]
/// The libusb transport.
pub struct UsbVendor {
    handle: rusb::DeviceHandle<rusb::Context>,
    iface: u8,
}

/// Opens the adapter at the bus address `detect` found, checks it is still a CH347, and claims the vendor interface.
pub fn open_usb(f: &super::Found) -> Result<Box<dyn Vendor>, String> {
    // [@ANCHOR: ch347_open_usb]
    let e = |e: rusb::Error| format!("libusb: {e}");
    let ctx = rusb::Context::new().map_err(e)?;
    for d in rusb::UsbContext::devices(&ctx).map_err(e)?.iter() {
        if d.bus_number() == f.bus && d.address() == f.address {
            let desc = d.device_descriptor().map_err(e)?;
            if desc.vendor_id() != super::VID || desc.product_id() != f.mode.pid {
                return Err(
                    "the device at that bus address is no longer the adapter that was found there"
                        .into(),
                );
            }
            let iface = if f.mode.pid == 0x55de {
                IFACE_F
            } else {
                IFACE_T
            };
            let handle = d.open().map_err(|x| {
                format!("{}. Next: install the udev rule ch347/70-ch347-bench.rules (group plugdev) and replug.", e(x))
            })?;
            let _ = handle.set_auto_detach_kernel_driver(true);
            handle.claim_interface(iface).map_err(e)?;
            return Ok(Box::new(UsbVendor { handle, iface }));
        }
    }
    Err("the adapter is no longer on the bus. Next: bench_ch347_status".into())
}

impl Vendor for UsbVendor {
    fn write(&mut self, data: &[u8]) -> Result<(), String> {
        // [@ANCHOR: ch347_usb_vendor_write]
        self.handle
            .write_bulk(EP_OUT, data, TIMEOUT)
            .map(|_| ())
            .map_err(|e| format!("bulk write: {e}"))
    }
    fn read(&mut self, max: usize) -> Result<Vec<u8>, String> {
        // [@ANCHOR: ch347_usb_vendor_read]
        let mut b = vec![0u8; max];
        let n = self
            .handle
            .read_bulk(EP_IN, &mut b, TIMEOUT)
            .map_err(|e| format!("bulk read: {e}"))?;
        b.truncate(n);
        Ok(b)
    }
}

impl Drop for UsbVendor {
    fn drop(&mut self) {
        let _ = self.handle.release_interface(self.iface);
    }
}

// SPI command bytes.
const SPI_CFG: u8 = 0xC0;
const SPI_CS: u8 = 0xC1;
const SPI_BOTH: u8 = 0xC2;
const SPI_IN: u8 = 0xC3;
const SPI_OUT: u8 = 0xC4;
const CS_ASSERT: u8 = 0x80; // change flag, level low (active)
const CS_RELEASE: u8 = 0xC0; // change flag, level high

// [@ANCHOR: bench_mcp_struct_spi_cfg]
/// SPI settings of one transfer.
pub struct SpiCfg {
    /// Chip select 0 or 1.
    pub cs: u8,
    /// SPI mode 0 to 3 (clock polarity and phase).
    pub mode: u8,
    /// Clock divisor code 0 to 7; a higher code is a slower clock.
    pub div: u8,
}

/// The 29-byte configuration packet.
pub fn spi_cfg_packet(c: &SpiCfg) -> [u8; 29] {
    // [@ANCHOR: ch347_spi_cfg_packet]
    let mut p = [0u8; 29];
    p[0] = SPI_CFG;
    p[1] = 26;
    p[5] = 4;
    p[6] = 1;
    p[9] = ((c.mode >> 1) & 1) << 1;
    p[11] = c.mode & 1;
    p[14] = 2;
    p[15] = (c.div & 7) << 3;
    p[19] = 7;
    p
}

fn cs_packet(cs: u8, level: u8) -> [u8; 13] {
    // [@ANCHOR: ch347_cs_packet]
    let mut p = [0u8; 13];
    p[0] = SPI_CS;
    p[1] = 10;
    if cs == 0 {
        p[3] = level;
    } else {
        p[8] = level;
    }
    p
}

/// One SPI transaction: chip select low, send `tx`, read `rx_len` bytes, chip select high (also after an error).
pub fn spi_transfer(
    v: &mut dyn Vendor,
    c: &SpiCfg,
    tx: &[u8],
    rx_len: usize,
    duplex: bool,
) -> Result<Vec<u8>, String> {
    // [@ANCHOR: ch347_spi_transfer]
    v.write(&spi_cfg_packet(c))?;
    v.read(64)
        .map_err(|e| format!("no answer to the SPI configuration: {e}"))?;
    v.write(&cs_packet(c.cs, CS_ASSERT))?;
    let r = if duplex {
        spi_duplex(v, tx)
    } else {
        spi_body(v, tx, rx_len)
    };
    let rel = v.write(&cs_packet(c.cs, CS_RELEASE));
    let out = r?;
    rel.map_err(|e| format!("chip select was not released: {e}"))?;
    Ok(out)
}

/// Clocks `tx` out and returns the bytes that came in at the same time (command 0xC2).
fn spi_duplex(v: &mut dyn Vendor, tx: &[u8]) -> Result<Vec<u8>, String> {
    // [@ANCHOR: ch347_spi_duplex]
    let mut out = Vec::new();
    for chunk in tx.chunks(MAX_CHUNK) {
        let mut p = vec![
            SPI_BOTH,
            (chunk.len() & 0xff) as u8,
            (chunk.len() >> 8) as u8,
        ];
        p.extend_from_slice(chunk);
        v.write(&p)?;
        let want = out.len() + chunk.len();
        while out.len() < want {
            let b = v.read(512).map_err(|e| format!("SPI duplex read: {e}"))?;
            if b.len() < 3 || b[0] != SPI_BOTH {
                return Err(format!("unexpected SPI duplex answer {b:02x?}"));
            }
            let len = b[1] as usize | (b[2] as usize) << 8;
            if b.len() - 3 < len || out.len() + len > want {
                return Err("the SPI duplex answer length does not fit".into());
            }
            out.extend_from_slice(&b[3..3 + len]);
        }
    }
    Ok(out)
}

fn spi_body(v: &mut dyn Vendor, tx: &[u8], rx_len: usize) -> Result<Vec<u8>, String> {
    // [@ANCHOR: ch347_spi_body]
    for chunk in tx.chunks(MAX_CHUNK) {
        let mut p = vec![
            SPI_OUT,
            (chunk.len() & 0xff) as u8,
            (chunk.len() >> 8) as u8,
        ];
        p.extend_from_slice(chunk);
        v.write(&p)?;
        v.read(8)
            .map_err(|e| format!("no answer to the SPI write: {e}"))?;
    }
    let mut out = Vec::new();
    if rx_len > 0 {
        let n = rx_len as u32;
        v.write(&[
            SPI_IN,
            4,
            0,
            n as u8,
            (n >> 8) as u8,
            (n >> 16) as u8,
            (n >> 24) as u8,
        ])?;
        while out.len() < rx_len {
            let b = v.read(510).map_err(|e| format!("SPI read: {e}"))?;
            if b.len() < 3 || b[0] != SPI_IN {
                return Err(format!("unexpected SPI read answer {b:02x?}"));
            }
            let len = b[1] as usize | (b[2] as usize) << 8;
            if b.len() - 3 < len || out.len() + len > rx_len {
                return Err("the SPI read answer length does not fit".into());
            }
            out.extend_from_slice(&b[3..3 + len]);
        }
    }
    Ok(out)
}

// I2C stream opcodes. The frame is the command byte, the stream and a 0x00 end byte, with no length field; checked on the unit (M1).
const I2C_CMD: u8 = 0xAA;
const OP_STA: u8 = 0x74;
const OP_STO: u8 = 0x75;
const OP_OUT: u8 = 0x80;
const OP_IN: u8 = 0xC0;
const OP_SET: u8 = 0x60;
const OP_END: u8 = 0x00;

fn i2c_frame(stream: &[u8]) -> Vec<u8> {
    // [@ANCHOR: ch347_i2c_frame]
    let mut p = vec![I2C_CMD];
    p.extend_from_slice(stream);
    p.push(OP_END);
    p
}

/// Speed code: 0 = 20 kHz, 1 = 100 kHz, 2 = 400 kHz, 3 = 750 kHz.
pub fn i2c_speed_code(hz: u32) -> Result<u8, String> {
    // [@ANCHOR: ch347_i2c_speed]
    match hz {
        20_000 => Ok(0),
        100_000 => Ok(1),
        400_000 => Ok(2),
        750_000 => Ok(3),
        _ => Err("speed_hz must be 20000, 100000, 400000 or 750000".into()),
    }
}

/// The stream of a write: start, address+W and data in one OUT run, stop.
pub fn i2c_write_stream(addr: u8, data: &[u8]) -> Result<Vec<u8>, String> {
    // [@ANCHOR: ch347_i2c_write_stream]
    if data.len() > 30 {
        return Err("at most 30 data bytes per I2C write".into());
    }
    let mut s = vec![OP_STA, OP_OUT | (data.len() as u8 + 1), addr << 1];
    s.extend_from_slice(data);
    s.push(OP_STO);
    Ok(i2c_frame(&s))
}

/// The stream of a read of `n` bytes: with `reg` bytes first written to the device and a repeated start, then address+R, the
/// bytes in (all but the last acknowledged), stop.
pub fn i2c_read_stream(addr: u8, reg: &[u8], n: usize) -> Result<Vec<u8>, String> {
    // [@ANCHOR: ch347_i2c_read_stream]
    if n == 0 || n > 30 || reg.len() > 4 {
        return Err("n must be 1 to 30 bytes and reg at most 4 bytes".into());
    }
    let rd = (addr << 1) | 1;
    let mut s = vec![OP_STA];
    if reg.is_empty() {
        s.extend_from_slice(&[OP_OUT | 1, rd]);
    } else {
        s.extend_from_slice(&[OP_OUT | (reg.len() as u8 + 1), addr << 1]);
        s.extend_from_slice(reg);
        s.extend_from_slice(&[OP_STA, OP_OUT | 1, rd]);
    }
    if n > 1 {
        s.push(OP_IN | (n as u8 - 1));
    }
    s.extend_from_slice(&[OP_IN, OP_STO]);
    Ok(i2c_frame(&s))
}

/// Sets the bus speed (no answer comes back).
fn i2c_set_speed(v: &mut dyn Vendor, speed: u8) -> Result<(), String> {
    // [@ANCHOR: ch347_i2c_set_speed]
    v.write(&i2c_frame(&[OP_SET | speed]))
}

/// The answer to a stream: one acknowledge byte per byte sent (1 = acknowledged), then the bytes read.
fn i2c_answer(v: &mut dyn Vendor, sent: usize, what: &str) -> Result<Vec<u8>, String> {
    // [@ANCHOR: ch347_i2c_answer]
    let b = v
        .read(512)
        .map_err(|e| format!("no answer to the I2C {what}: {e}"))?;
    if b.len() < sent {
        return Err(format!(
            "the I2C {what} answer {b:02x?} is shorter than the {sent} acknowledge bytes"
        ));
    }
    Ok(b)
}

/// Writes `data` to `addr`; true when every byte (address included) was acknowledged.
pub fn i2c_write(v: &mut dyn Vendor, speed: u8, addr: u8, data: &[u8]) -> Result<bool, String> {
    // [@ANCHOR: ch347_i2c_write]
    let frame = i2c_write_stream(addr, data)?;
    i2c_set_speed(v, speed)?;
    v.write(&frame)?;
    let b = i2c_answer(v, data.len() + 1, "write")?;
    Ok(b[..data.len() + 1].iter().all(|&x| x == 1))
}

/// Reads `n` bytes from `addr` (after writing `reg`, if any); Ok(None) when an address byte was not acknowledged.
pub fn i2c_read(
    v: &mut dyn Vendor,
    speed: u8,
    addr: u8,
    reg: &[u8],
    n: usize,
) -> Result<Option<Vec<u8>>, String> {
    // [@ANCHOR: ch347_i2c_read]
    let frame = i2c_read_stream(addr, reg, n)?;
    i2c_set_speed(v, speed)?;
    v.write(&frame)?;
    let acks = if reg.is_empty() { 1 } else { reg.len() + 2 };
    let b = i2c_answer(v, acks, "read")?;
    if !b[..acks].iter().all(|&x| x == 1) {
        return Ok(None);
    }
    if b.len() < acks + n {
        return Err(format!(
            "the I2C read answer {b:02x?} has fewer than {n} data bytes"
        ));
    }
    Ok(Some(b[acks..acks + n].to_vec()))
}

/// Addresses 0x08 to 0x77 that acknowledge a write of no data.
pub fn i2c_scan(v: &mut dyn Vendor, speed: u8) -> Result<Vec<u8>, String> {
    // [@ANCHOR: ch347_i2c_scan]
    let mut found = Vec::new();
    for a in 0x08..=0x77u8 {
        if i2c_write(v, speed, a, &[])? {
            found.push(a);
        }
    }
    Ok(found)
}
