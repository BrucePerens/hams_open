// SPDX-License-Identifier: AGPL-3.0-or-later
//! A simulated bench FX2 for the tests: it answers the vendor requests of `hardware/fx2_bench/PROTOCOL.md` and enforces
//! the rules the firmware enforces (only drivable pins are outputs, an output needs a maximum on-time, a missing I2C
//! device does not acknowledge). Switches inject the faults the tools must survive. The state is shared, so a test can
//! look at what the host did after the call.

use super::proto::*;
use crate::config::Instrument;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

// [@ANCHOR: bench_mcp_struct_fx2_sim_state]
pub struct State {
    pub info: Info,
    /// Output-enable bit per pin, driven level per pin, maximum on-time per pin (ms).
    pub oe: u16,
    pub level: u16,
    pub max_on: [u16; 16],
    /// Levels the pins show when nothing drives them (bit n = pin n).
    pub inputs: u16,
    /// I2C devices: address to register memory; the pointer is the last register written.
    pub i2c: HashMap<u8, Vec<u8>>,
    pub i2c_ptr: u8,
    pub i2c_pending_stop: bool,
    pub spi_cfg: Vec<u8>,
    pub spi_result: Vec<u8>,
    /// The samples a capture returns, and the count the host asked for.
    pub capture: Vec<u8>,
    pub capture_n: usize,
    pub capture_cfg: Vec<u8>,
    /// Pulses started (pin, active level, width us, gap us, count) and how many status polls say busy.
    pub pulses: Vec<(u8, u8, u32, u32, u16)>,
    pub pulse_busy_polls: u32,
    /// Frequency present on a pin, hertz; and the pin and gate of the measurement in progress.
    pub freq_hz: HashMap<u8, f64>,
    pub freq_pending: Option<(u8, u16)>,
    /// Faults.
    pub fail_after: Option<usize>,
    pub ignore_release: bool,
    pub self_test_result: u8,
    /// Every request seen: (request, value, index, data).
    pub log: Vec<(u8, u16, u16, Vec<u8>)>,
}

// [@ANCHOR: bench_mcp_struct_fx2_sim]
#[derive(Clone)]
pub struct SimFx2(pub Arc<Mutex<State>>);

pub fn bench_info() -> Info {
    Info {
        major: 0,
        minor: 2,
        devtype: DEVTYPE_BENCH,
        firmware: (0, 1, 0),
        board: 1,
        caps: CAP_HW_TIMEOUT
            | CAP_HEARTBEAT
            | CAP_SAFE_ON_RESET
            | CAP_I2C
            | CAP_SPI
            | CAP_CAPTURE
            | CAP_PULSE
            | CAP_FREQ
            | CAP_SELF_TEST,
        default_max_on_ms: 1000,
        heartbeat_ms: 2000,
        drivable: 0xFF,
    }
}

impl SimFx2 {
    pub fn new() -> SimFx2 {
        let mut i2c = HashMap::new();
        i2c.insert(0x50, (0..=255u8).collect::<Vec<u8>>());
        SimFx2(Arc::new(Mutex::new(State {
            info: bench_info(),
            oe: 0,
            level: 0,
            max_on: [0; 16],
            inputs: 0,
            i2c,
            i2c_ptr: 0,
            i2c_pending_stop: true,
            spi_cfg: vec![],
            spi_result: vec![],
            capture: (0..=255u8).cycle().take(CAPTURE_MAX_SAMPLES).collect(),
            capture_n: 0,
            capture_cfg: vec![],
            pulses: vec![],
            pulse_busy_polls: 1,
            freq_hz: HashMap::new(),
            freq_pending: None,
            fail_after: None,
            ignore_release: false,
            self_test_result: 0,
            log: vec![],
        })))
    }
    /// A connector for `call_with`: every call gets a handle on this simulator.
    pub fn connector(&self) -> impl Fn(&Instrument) -> Result<Box<dyn Fx2Link>, String> {
        let me = self.clone();
        move |_| Ok(Box::new(me.clone()))
    }
    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }
}

impl Fx2Link for SimFx2 {
    fn control_in(
        &mut self,
        req: u8,
        value: u16,
        index: u16,
        len: usize,
    ) -> Result<Vec<u8>, LinkError> {
        let mut s = self.0.lock().unwrap();
        s.log.push((req, value, index, vec![]));
        if let Some(n) = s.fail_after.as_mut() {
            if *n == 0 {
                return Err(LinkError::Io("simulated unplug".into()));
            }
            *n -= 1;
        }
        let mut out = match req {
            REQ_GET_INFO => encode_info(&s.info),
            REQ_PIN_GET => {
                let lv = (s.level & s.oe) | (s.inputs & !s.oe);
                let mut b = s.oe.to_le_bytes().to_vec();
                b.extend_from_slice(&lv.to_le_bytes());
                b
            }
            REQ_I2C_READ => {
                let addr = value as u8;
                let count = (value >> 8) as usize;
                let mem = s.i2c.get(&addr).ok_or(LinkError::Stall)?;
                let p = s.i2c_ptr as usize;
                (0..count).map(|k| mem[(p + k) % mem.len()]).collect()
            }
            REQ_SPI_RESULT => s.spi_result.clone(),
            REQ_CAPTURE_STATUS => {
                let mut b = vec![u8::from(!s.capture_cfg.is_empty())];
                b.extend_from_slice(&(s.capture_n as u16).to_le_bytes());
                b
            }
            REQ_CAPTURE_READ => {
                let off = value as usize;
                s.capture
                    .iter()
                    .take(s.capture_n)
                    .skip(off)
                    .take(len)
                    .copied()
                    .collect()
            }
            REQ_PULSE_STATUS => {
                if s.pulse_busy_polls > 0 {
                    s.pulse_busy_polls -= 1;
                    vec![1]
                } else {
                    vec![0]
                }
            }
            REQ_FREQ_RESULT => {
                let (pin, gate) = s.freq_pending.ok_or(LinkError::Stall)?;
                let hz = s.freq_hz.get(&pin).copied().unwrap_or(0.0);
                ((hz * gate as f64 / 1000.0).round() as u32)
                    .to_le_bytes()
                    .to_vec()
            }
            REQ_SELF_TEST => vec![s.self_test_result],
            _ => return Err(LinkError::Stall),
        };
        out.truncate(len);
        Ok(out)
    }

    fn control_out(
        &mut self,
        req: u8,
        value: u16,
        index: u16,
        data: &[u8],
    ) -> Result<(), LinkError> {
        let mut s = self.0.lock().unwrap();
        s.log.push((req, value, index, data.to_vec()));
        if let Some(n) = s.fail_after.as_mut() {
            if *n == 0 {
                return Err(LinkError::Io("simulated unplug".into()));
            }
            *n -= 1;
        }
        let pin = value as u8;
        match req {
            REQ_PIN_CONFIG => {
                let on_ms =
                    u16::from_le_bytes([*data.first().unwrap_or(&0), *data.get(1).unwrap_or(&0)]);
                if pin >= 16 || index & 1 == 0 {
                    s.oe &= !(1 << (pin & 15));
                    return Ok(());
                }
                if pin >= 8 || s.info.drivable & (1 << pin) == 0 || on_ms == 0 {
                    return Err(LinkError::Stall);
                }
                s.oe |= 1 << pin;
                s.max_on[pin as usize] = on_ms;
            }
            REQ_PIN_SET => {
                if pin >= 16 || s.oe & (1 << pin) == 0 {
                    return Err(LinkError::Stall);
                }
                if index & 1 == 1 {
                    s.level |= 1 << pin;
                } else {
                    s.level &= !(1 << pin);
                }
            }
            REQ_RELEASE_ALL => {
                if !s.ignore_release {
                    s.oe = 0;
                    s.level = 0;
                }
            }
            REQ_I2C_SPEED => {}
            REQ_I2C_WRITE => {
                let addr = value as u8;
                if !s.i2c.contains_key(&addr) {
                    return Err(LinkError::Stall);
                }
                if let Some((&reg, rest)) = data.split_first() {
                    s.i2c_ptr = reg;
                    let mem = s.i2c.get_mut(&addr).unwrap();
                    for (k, b) in rest.iter().enumerate() {
                        let n = mem.len();
                        mem[(reg as usize + k) % n] = *b;
                    }
                }
                s.i2c_pending_stop = index & 1 == 0;
            }
            REQ_SPI_CONFIG => s.spi_cfg = data.to_vec(),
            REQ_SPI_XFER => {
                if s.spi_cfg.is_empty() {
                    return Err(LinkError::Stall);
                }
                // The simulated slave answers with each byte inverted.
                s.spi_result = data.iter().map(|b| !b).collect();
            }
            REQ_CAPTURE_START => {
                let n = u16::from_le_bytes([data[1], data[2]]) as usize;
                s.capture_cfg = data.to_vec();
                s.capture_n = n.min(CAPTURE_MAX_SAMPLES);
            }
            REQ_PULSE => {
                let p = data[0];
                if p >= 8 || s.oe & (1 << p) == 0 {
                    return Err(LinkError::Stall);
                }
                let width = u32::from_le_bytes([data[2], data[3], data[4], data[5]]);
                if width as u64 > s.max_on[p as usize] as u64 * 1000 {
                    return Err(LinkError::Stall);
                }
                let gap = u32::from_le_bytes([data[6], data[7], data[8], data[9]]);
                let count = u16::from_le_bytes([data[10], data[11]]);
                s.pulses.push((p, data[1], width, gap, count));
            }
            REQ_FREQ_START => {
                s.freq_pending = Some((data[0], u16::from_le_bytes([data[1], data[2]])))
            }
            _ => return Err(LinkError::Stall),
        }
        Ok(())
    }
}
