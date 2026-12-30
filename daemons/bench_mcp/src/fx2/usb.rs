// SPDX-License-Identifier: AGPL-3.0-or-later
//! The libusb transport of the bench FX2: vendor control requests on endpoint zero, through `rusb`. Not run by any unit
//! test (no board): the simulator in `testkit.rs` stands in for it, and `tests/hil_fx2.rs` is the owner's check on a real board.

use super::proto::{Fx2Link, LinkError};
use crate::config::Instrument;
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_millis(1000);
/// bmRequestType: vendor, device; IN (0xC0) or OUT (0x40).
const VENDOR_IN: u8 = 0xC0;
const VENDOR_OUT: u8 = 0x40;

// [@ANCHOR: bench_mcp_struct_fx2_usb]
pub struct UsbFx2 {
    handle: rusb::DeviceHandle<rusb::Context>,
}

/// Opens the board with the config's USB id (and serial number, when the entry names one). Takes the only match; two
/// matches without a serial number are refused, so the tool never picks a board by luck.
pub fn open_usb(inst: &Instrument) -> Result<Box<dyn Fx2Link>, String> {
    // [@ANCHOR: fx2_open_usb]
    let e = |e: rusb::Error| format!("libusb: {e}");
    let (vid, pid) = inst.fx2.usb_id;
    let ctx = rusb::Context::new().map_err(e)?;
    let mut found = Vec::new();
    for d in rusb::UsbContext::devices(&ctx).map_err(e)?.iter() {
        let Ok(desc) = d.device_descriptor() else {
            continue;
        };
        if desc.vendor_id() != vid || desc.product_id() != pid {
            continue;
        }
        let Ok(h) = d.open() else {
            found.push((d, None));
            continue;
        };
        let sn = desc
            .serial_number_string_index()
            .and_then(|_| h.read_serial_number_string_ascii(&desc).ok());
        found.push((d, sn));
    }
    let want = inst.serial.as_deref();
    let mut hits: Vec<_> = found
        .into_iter()
        .filter(|(_, sn)| want.is_none() || sn.as_deref() == want)
        .collect();
    let (dev, _) = match hits.len() {
        0 => {
            return Err(format!(
                "no USB device {vid:04x}:{pid:04x}{} on the bus. Next: check the cable, and that the bench image is loaded (hardware/fx2_bench).",
                want.map(|s| format!(" with serial {s}")).unwrap_or_default()
            ))
        }
        1 => hits.remove(0),
        n => {
            return Err(format!(
                "{n} devices match {vid:04x}:{pid:04x}; set \"serial\" in the instrument entry to choose one"
            ))
        }
    };
    let handle = dev.open().map_err(|x| {
        format!("{}. Next: install a udev rule giving the bench user access to {vid:04x}:{pid:04x} and replug.", e(x))
    })?;
    Ok(Box::new(UsbFx2 { handle }))
}

impl Fx2Link for UsbFx2 {
    fn control_in(
        &mut self,
        req: u8,
        value: u16,
        index: u16,
        len: usize,
    ) -> Result<Vec<u8>, LinkError> {
        // [@ANCHOR: fx2_usb_control_in]
        let mut b = vec![0u8; len];
        match self
            .handle
            .read_control(VENDOR_IN, req, value, index, &mut b, TIMEOUT)
        {
            Ok(n) => {
                b.truncate(n);
                Ok(b)
            }
            Err(rusb::Error::Pipe) => Err(LinkError::Stall),
            Err(e) => Err(LinkError::Io(e.to_string())),
        }
    }
    fn control_out(
        &mut self,
        req: u8,
        value: u16,
        index: u16,
        data: &[u8],
    ) -> Result<(), LinkError> {
        // [@ANCHOR: fx2_usb_control_out]
        match self
            .handle
            .write_control(VENDOR_OUT, req, value, index, data, TIMEOUT)
        {
            Ok(_) => Ok(()),
            Err(rusb::Error::Pipe) => Err(LinkError::Stall),
            Err(e) => Err(LinkError::Io(e.to_string())),
        }
    }
}
