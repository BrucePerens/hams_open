// SPDX-License-Identifier: AGPL-3.0-or-later
//! The C-Media CM6646 USB rig interface as a channel driver bank: its 7 GPIO lines, driven from
//! the host over USB HID. The amplifier key line is one of them, a `ptt` channel the rig's handle
//! drives ([`crate::channel::Switchboard::amp_key`]).
//!
//! The bytes of the HID report are the job of a [`HidGpio`] implementation: [`HidrawGpio`] writes
//! them to a Linux `/dev/hidrawN` node, [`VirtualHidGpio`] keeps them for tests. The CM6646
//! datasheet is not among the manuals, so [`HidrawGpio`] uses the report of the C-Media CM108
//! family (as Hamlib's `cm108.c` documents it): four bytes after the report number, the GPIO
//! output levels, then the data-direction register, in bits 0 to 3 (GPIO1 to GPIO4). A line above
//! 3 is refused until the CM6646's own report is confirmed against its datasheet.

use crate::channel::{BoxFuture, ChannelDriver};
use crate::error::{StationError, StationErrorKind};
use std::sync::{Arc, Mutex};

/// The CM6646 has seven GPIO lines, numbered 0 to 6 here.
pub const GPIO_LINES: u32 = 7;

/// The device end: sets the GPIO output levels with one HID output report.
pub trait HidGpio: Send + Sync {
    /// Drives the lines in `mask` to the levels in `levels` (bit n is line n); other lines keep
    /// their level.
    fn write_gpio(&self, mask: u8, levels: u8) -> Result<(), StationError>;
}

// [@ANCHOR: radioctl_station_cm6646_bank]
/// The CM6646's GPIO lines as a channel driver. It keeps the levels it has written, writes only
/// the line asked for, and every line starts released (low) when the bank is built.
pub struct Cm6646Bank {
    device: Arc<dyn HidGpio>,
    levels: Mutex<u8>,
}

impl Cm6646Bank {
    // [@ANCHOR: radioctl_station_cm6646_bank_new]
    /// A bank on `device`. Nothing is written until a line is.
    pub fn new(device: Arc<dyn HidGpio>) -> Cm6646Bank {
        Cm6646Bank {
            device,
            levels: Mutex::new(0),
        }
    }

    // [@ANCHOR: radioctl_station_cm6646_bank_set]
    fn set(&self, line: u32, on: bool) -> Result<(), StationError> {
        if line >= GPIO_LINES {
            return Err(StationError::new(
                StationErrorKind::Config,
                format!(
                    "the CM6646 has GPIO lines 0 to {}, not {line}",
                    GPIO_LINES - 1
                ),
            ));
        }
        let bit = 1u8 << line;
        let mut levels = self.levels.lock().unwrap_or_else(|p| p.into_inner());
        self.device.write_gpio(bit, if on { bit } else { 0 })?;
        if on {
            *levels |= bit;
        } else {
            *levels &= !bit;
        }
        Ok(())
    }
}

impl ChannelDriver for Cm6646Bank {
    // [@ANCHOR: radioctl_station_cm6646_write_line]
    fn write_line(&self, line: u32, on: bool) -> BoxFuture<'_, Result<(), StationError>> {
        Box::pin(async move { self.set(line, on) })
    }

    // [@ANCHOR: radioctl_station_cm6646_read_line]
    /// The level last written (the interface's input report is not read).
    fn read_line(&self, line: u32) -> BoxFuture<'_, Result<bool, StationError>> {
        Box::pin(async move {
            let levels = *self.levels.lock().unwrap_or_else(|p| p.into_inner());
            Ok(line < GPIO_LINES && levels & (1 << line) != 0)
        })
    }

    fn can_read_back(&self) -> bool {
        false
    }
}

// [@ANCHOR: radioctl_station_cm6646_hidraw_report]
/// The HID output report for lines in `mask` at `levels`: report number 0, a zero byte, the output
/// levels, the data-direction bits (1 = output), and the S/PDIF byte. Lines 0 to 3 only.
pub fn hidraw_report(mask: u8, levels: u8) -> Result<[u8; 5], StationError> {
    if mask & !0x0F != 0 {
        return Err(StationError::new(
            StationErrorKind::Config,
            "the HID report reaches GPIO lines 0 to 3 only (the CM6646's own layout is not confirmed)",
        ));
    }
    Ok([0x00, 0x00, levels & mask, mask, 0x00])
}

// [@ANCHOR: radioctl_station_cm6646_hidraw]
/// The interface's GPIO over a Linux hidraw node: each write is one output report, written to
/// the node. The interface keeps the levels of lines a report does not name.
pub struct HidrawGpio {
    node: Mutex<std::fs::File>,
}

impl HidrawGpio {
    // [@ANCHOR: radioctl_station_cm6646_hidraw_open]
    /// Opens the node (`/dev/hidrawN`) for writing; no report is written.
    pub fn open(path: &std::path::Path) -> Result<HidrawGpio, StationError> {
        let node = std::fs::OpenOptions::new()
            .write(true)
            .open(path)
            .map_err(|e| {
                StationError::new(
                    StationErrorKind::Driver,
                    format!("cannot open {}: {e}", path.display()),
                )
            })?;
        Ok(HidrawGpio {
            node: Mutex::new(node),
        })
    }
}

impl HidGpio for HidrawGpio {
    // [@ANCHOR: radioctl_station_cm6646_hidraw_write_gpio]
    fn write_gpio(&self, mask: u8, levels: u8) -> Result<(), StationError> {
        use std::io::Write;
        let report = hidraw_report(mask, levels)?;
        let mut node = self.node.lock().unwrap_or_else(|p| p.into_inner());
        node.write_all(&report).map_err(|e| {
            StationError::new(
                StationErrorKind::Driver,
                format!("hidraw write failed: {e}"),
            )
        })
    }
}

// [@ANCHOR: radioctl_station_cm6646_virtual_device]
/// A virtual interface for tests: keeps the levels and every write's `(mask, levels)`.
#[derive(Default)]
pub struct VirtualHidGpio {
    state: Mutex<(u8, Vec<(u8, u8)>)>,
}

impl VirtualHidGpio {
    /// The levels now.
    pub fn levels(&self) -> u8 {
        self.state.lock().unwrap_or_else(|p| p.into_inner()).0
    }

    /// Every write, in order.
    pub fn writes(&self) -> Vec<(u8, u8)> {
        self.state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .1
            .clone()
    }
}

impl HidGpio for VirtualHidGpio {
    // [@ANCHOR: radioctl_station_cm6646_virtual_write_gpio]
    fn write_gpio(&self, mask: u8, levels: u8) -> Result<(), StationError> {
        let mut g = self.state.lock().unwrap_or_else(|p| p.into_inner());
        g.0 = (g.0 & !mask) | (levels & mask);
        g.1.push((mask, levels));
        Ok(())
    }
}
