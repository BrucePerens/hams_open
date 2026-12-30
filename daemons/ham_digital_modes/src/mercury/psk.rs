// SPDX-License-Identifier: AGPL-3.0-or-later

//! Mercury 1.9.27's few-carrier differential PSK frames, PSK3 (rung 2 of the BW2300 and BW2750 ladders) and PSKC (the short control
//! frame), written from `docs/references/MERCURY_SPEC_PSK.md`: the layout (scrambling phases, markers, data cells, bit permutation),
//! the transmitter (differential QPSK on three staggered carriers, peak reduction) and a streaming receiver that finds a frame
//! from its marker symbols and the fourth power of its data, with no preamble. Pure functions on samples (8000 Hz, i16). Not a
//! copy of Mercury's code: the spec describes the waveform in our words; the two code tables are data files.

use super::mfsk::crc16;
use super::ofdm::Code;
use rustfft::num_complex::Complex64 as C64;
use std::f64::consts::PI;

pub const FS: f64 = 8000.0;
/// Samples a symbol (100 baud).
pub const SPS: usize = 80;
/// The receiver runs at FS / DEC = 1600 Hz, RSPS samples a symbol.
const DEC: usize = 5;
const RSPS: usize = SPS / DEC;
/// Lead-in symbols before the frame's reference symbol.
const LEAD: usize = 8;
/// Peak of the transmitted audio.
pub const PEAK: f64 = 16384.0;
const LPF_N: usize = 161;
/// Two symbols of z samples: a detection waits this long for a better start.
const RX_LAG: i64 = (2 * RSPS) as i64;

/// A frame layout (spec section 1).
// [@ANCHOR: mercury_psk_level]
pub struct Level {
    pub name: &'static str,
    /// Mercury's mode number (PSK3 110, PSKC 111).
    pub mode_number: u16,
    /// Position in Mercury's table of PSK layouts: part of the scrambling seeds.
    pub index: u32,
    pub fc: [f64; 3],
    pub nsym: usize,
    pub nmark: usize,
    pub code: &'static str,
    /// The frame search's detection threshold.
    pub chi_min: f64,
}

/// The data frame: 133 payload bytes in 3.86 s.
pub const PSK3: Level = Level {
    name: "PSK3",
    mode_number: 110,
    index: 0,
    fc: [900.0, 1500.0, 2100.0],
    nsym: 375,
    nmark: 12,
    code: "H_IRA_2172_1080",
    chi_min: 20.0,
};
/// The short control frame: 14 payload bytes in 1.44 s.
pub const PSKC: Level = Level {
    name: "PSKC",
    mode_number: 111,
    index: 3,
    fc: [900.0, 1500.0, 2100.0],
    nsym: 133,
    nmark: 24,
    code: "H_IRA_648_128",
    chi_min: 12.0,
};

/// The level of a mode name ("PSK3" or "PSKC").
// [@ANCHOR: mercury_psk_level_by_name]
pub fn level_by_name(name: &str) -> Option<&'static Level> {
    [&PSK3, &PSKC]
        .into_iter()
        .find(|l| l.name.eq_ignore_ascii_case(name))
}

/// Gray QPSK, v = 2 b0 + b1.
const CST: [C64; 4] = [
    C64 { re: 1.0, im: 0.0 },
    C64 { re: 0.0, im: 1.0 },
    C64 { re: 0.0, im: -1.0 },
    C64 { re: -1.0, im: 0.0 },
];

// [@ANCHOR: mercury_psk_xorshift32]
fn xs32(s: &mut u32) -> u32 {
    let mut x = *s;
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    *s = x;
    x
}

/// The one-symbol raised cosine (roll-off 1) at `sps` samples a symbol: i = -sps/2..sps/2, x = i / (sps/2).
// [@ANCHOR: mercury_psk_pulse]
fn pulse(sps: usize) -> Vec<f64> {
    let t = sps as f64 / 2.0;
    let half = (sps / 2) as i64;
    (-half..=half)
        .map(|i| {
            let x = i as f64 / t;
            if i == 0 {
                1.0
            } else if ((i as f64).abs() - t / 2.0).abs() < 1e-9 {
                0.5
            } else {
                (PI * x).sin() * (PI * x).cos() / (x * PI * (1.0 - 4.0 * x * x))
            }
        })
        .collect()
}

// [@ANCHOR: ham_digital_modes_mercury_layout]
/// The layout both ends compute (spec section 3).
struct Layout {
    nc: usize,
    /// Scrambling phasor [carrier][symbol].
    ph: Vec<Vec<C64>>,
    pil: Vec<Vec<bool>>,
    /// Data cell number, or -1.
    cell: Vec<Vec<i32>>,
    ncell: usize,
    perm: Vec<usize>,
    /// Stagger of each carrier, samples at 8 kHz.
    st: [usize; 3],
}

impl Layout {
    // [@ANCHOR: mercury_psk_layout]
    fn new(lv: &Level, n: usize) -> Layout {
        let nc = lv.fc.len();
        let nsym = lv.nsym;
        let mut ph = vec![vec![C64::new(1.0, 0.0); nsym]; nc];
        let mut pil = vec![vec![false; nsym]; nc];
        let mut cell = vec![vec![-1i32; nsym]; nc];
        for c in 0..nc {
            let mut s = 0x9E37_79B9u32 ^ (lv.index * 131 + c as u32 * 7919 + 1);
            for p in ph[c].iter_mut() {
                let d = xs32(&mut s) & 15;
                *p = C64::from_polar(1.0, 2.0 * PI * d as f64 / 16.0);
            }
            for j in 0..lv.nmark {
                let mut k = 2
                    + (((j as f64 + 0.5 + c as f64 / nc as f64) * (nsym - 2) as f64)
                        / lv.nmark as f64) as usize;
                if k >= nsym {
                    k -= nsym - 2;
                }
                pil[c][k] = true;
            }
        }
        let mut ncell = 0usize;
        for k in 1..nsym {
            for c in 0..nc {
                if !pil[c][k] {
                    cell[c][k] = ncell as i32;
                    ncell += 1;
                }
            }
        }
        assert_eq!(2 * ncell, n, "layout does not fill the code");
        let mut perm: Vec<usize> = (0..n).collect();
        let mut ps = 0x2545_F491u32 ^ n as u32;
        for i in (1..n).rev() {
            let j = (xs32(&mut ps) % (i as u32 + 1)) as usize;
            perm.swap(i, j);
        }
        Layout {
            nc,
            ph,
            pil,
            cell,
            ncell,
            perm,
            st: [0, 25, 55],
        }
    }
}

/// One PSK frame type: its layout, code and transmitter. Receivers are [`Rx`].
// [@ANCHOR: mercury_psk_modem]
pub struct Psk {
    pub lv: &'static Level,
    code: Code,
    n: usize,
    k: usize,
    lay: Layout,
    txp: Vec<f64>,
}

const CLIP_DB: f64 = 2.0;
const CLIP_ROUNDS: usize = 6;
const CLIP_TAPS: usize = 129;
const CLIP_MARGIN: f64 = 400.0;

impl Psk {
    // [@ANCHOR: mercury_psk_new]
    pub fn new(lv: &'static Level) -> Psk {
        let code = Code::new(lv.code);
        let k = code.k;
        let n = code.k + code.npar;
        Psk {
            lv,
            lay: Layout::new(lv, n),
            code,
            n,
            k,
            txp: pulse(SPS),
        }
    }

    /// Frame bytes: the payload and its 2 byte CRC (PSK3 135, PSKC 16).
    pub fn frame_bytes(&self) -> usize {
        self.k / 8
    }

    /// Payload bytes (PSK3 133, PSKC 14).
    pub fn payload_bytes(&self) -> usize {
        self.k / 8 - 2
    }

    /// Samples one frame has on the air.
    // [@ANCHOR: mercury_psk_tx_samples]
    pub fn tx_samples(&self) -> usize {
        (LEAD + self.lv.nsym + 1) * SPS + self.txp.len() + SPS
    }

    /// The frame bytes of a payload (zero padded or cut to `payload_bytes`) with the CRC, big-endian, XORed with `seed`.
    // [@ANCHOR: mercury_psk_make_frame]
    pub fn make_frame(&self, payload: &[u8], seed: u16) -> Vec<u8> {
        let nb = self.frame_bytes();
        let mut f = vec![0u8; nb];
        let n = payload.len().min(nb - 2);
        f[..n].copy_from_slice(&payload[..n]);
        let c = crc16(&f[..nb - 2]) ^ seed;
        f[nb - 2] = (c >> 8) as u8;
        f[nb - 1] = c as u8;
        f
    }

    /// The coded bits of a frame (information bits first).
    // [@ANCHOR: mercury_psk_codeword]
    fn codeword(&self, frame: &[u8]) -> Vec<u8> {
        let mut cw: Vec<u8> = (0..self.k)
            .map(|i| (frame[i >> 3] >> (7 - (i & 7))) & 1)
            .collect();
        let par = self.code.parity(&cw);
        cw.extend_from_slice(&par);
        cw
    }

    /// The audio of `frame` (frame_bytes, CRC included), at peak 16384 (spec section 4).
    // [@ANCHOR: mercury_psk_modulate]
    pub fn modulate(&self, frame: &[u8]) -> Vec<i16> {
        assert_eq!(frame.len(), self.frame_bytes());
        let (lv, lay) = (self.lv, &self.lay);
        let cw = self.codeword(frame);
        let n = self.tx_samples();
        let mut acc = vec![0f64; n];
        let mut s = 0x00C0_FFEEu32 ^ lv.index;
        for c in 0..lay.nc {
            let mut bb = vec![C64::new(0.0, 0.0); n];
            let mut d = CST[(xs32(&mut s) & 3) as usize];
            for i in 0..LEAD + lv.nsym {
                let x = if i < LEAD {
                    CST[(xs32(&mut s) & 3) as usize]
                } else {
                    let k = i - LEAD;
                    if k == 0 {
                        d = CST[(xs32(&mut s) & 3) as usize];
                    } else if !lay.pil[c][k] {
                        let j = lay.cell[c][k] as usize;
                        let v = 2 * cw[lay.perm[2 * j]] as usize + cw[lay.perm[2 * j + 1]] as usize;
                        d *= CST[v];
                    }
                    d * lay.ph[c][k].conj()
                };
                let base = lay.st[c] + i * SPS;
                for (t, h) in self.txp.iter().enumerate() {
                    bb[base + t] += x * *h;
                }
            }
            let w = 2.0 * PI * lv.fc[c] / FS;
            for (i, b) in bb.iter().enumerate() {
                let a = w * i as f64;
                acc[i] += b.re * a.cos() - b.im * a.sin();
            }
        }
        self.clip(&mut acc);
        let pk = acc.iter().fold(0f64, |m, v| m.max(v.abs()));
        let g = if pk > 0.0 { PEAK / pk } else { 0.0 };
        acc.iter()
            .map(|v| (v * g).round_ties_even() as i16)
            .collect()
    }

    /// Peak reduction (spec section 4 step 5): clip CLIP_DB under the peak and band-pass, CLIP_ROUNDS times.
    // [@ANCHOR: mercury_psk_clip]
    fn clip(&self, x: &mut [f64]) {
        let lv = self.lv;
        let hc = CLIP_TAPS / 2;
        let f1 = (lv.fc[0] - CLIP_MARGIN) / FS;
        let f2 = (lv.fc[2] + CLIP_MARGIN) / FS;
        let h: Vec<f64> = (0..CLIP_TAPS)
            .map(|i| {
                let t = i as f64 - hc as f64;
                let w = 0.54 - 0.46 * (2.0 * PI * i as f64 / (CLIP_TAPS - 1) as f64).cos();
                w * if t == 0.0 {
                    2.0 * (f2 - f1)
                } else {
                    ((2.0 * PI * f2 * t).sin() - (2.0 * PI * f1 * t).sin()) / (PI * t)
                }
            })
            .collect();
        let over = 10f64.powf(CLIP_DB / 20.0);
        let n = x.len();
        let mut t = vec![0f64; n];
        for _ in 0..CLIP_ROUNDS {
            let pk = x.iter().fold(0f64, |m, v| m.max(v.abs()));
            if pk <= 0.0 {
                break;
            }
            let lim = pk / over;
            for (a, b) in t.iter_mut().zip(x.iter()) {
                *a = b.clamp(-lim, lim);
            }
            // x[i] = sum_m h[m] t[i + hc - m]
            for (i, xi) in x.iter_mut().enumerate() {
                let mut a = 0.0;
                for (m, hm) in h.iter().enumerate() {
                    let j = (i + hc) as i64 - m as i64;
                    if j >= 0 && (j as usize) < n {
                        a += hm * t[j as usize];
                    }
                }
                *xi = a;
            }
        }
    }

    /// The first full decode in `samples` (a fresh receiver), or None.
    // [@ANCHOR: mercury_psk_demod]
    pub fn demod(&self, samples: &[i16], seed: u16, accept_plain: bool) -> Option<Decoded> {
        let mut rx = Rx::new(self);
        rx.set_seed(seed, accept_plain);
        rx.feed(samples).into_iter().next()
    }
}

// [@ANCHOR: ham_digital_modes_mercury_psk_decoded]
/// A decoded frame.
#[derive(Clone, Debug)]
pub struct Decoded {
    /// frame_bytes, the CRC included.
    pub frame: Vec<u8>,
    /// The CRC matched the session seed (false: the plain CRC).
    pub seeded: bool,
    /// The markers' raw reading, dB.
    pub raw_snr_db: f32,
    /// The reading on the scale of the other modes (the burst's S/N in 3 kHz).
    pub snr_db: f32,
    /// Receiver sample (counted from its start) of the frame's end of decode.
    pub at: u64,
}

const RAW_KNOT: [f32; 14] = [
    5.9, 6.6, 7.3, 8.0, 8.7, 9.5, 10.4, 11.2, 12.1, 13.0, 13.9, 14.8, 15.7, 16.6,
];
const BURST_KNOT: [f32; 14] = [
    -6.4, -5.4, -4.4, -3.4, -2.4, -1.4, -0.4, 0.6, 1.6, 2.6, 3.6, 4.6, 5.6, 6.6,
];

/// The marker reading on the scale of the other modes (spec section 5, "SNR reading").
// [@ANCHOR: mercury_psk_burst_snr]
pub fn burst_snr(raw: f32) -> f32 {
    let n = RAW_KNOT.len();
    if raw <= RAW_KNOT[0] {
        return raw + BURST_KNOT[0] - RAW_KNOT[0];
    }
    if raw >= RAW_KNOT[n - 1] {
        return raw + BURST_KNOT[n - 1] - RAW_KNOT[n - 1];
    }
    let mut i = 1;
    while RAW_KNOT[i] < raw {
        i += 1;
    }
    let t = (raw - RAW_KNOT[i - 1]) / (RAW_KNOT[i] - RAW_KNOT[i - 1]);
    BURST_KNOT[i - 1] + t * (BURST_KNOT[i] - BURST_KNOT[i - 1])
}

// [@ANCHOR: mercury_psk_unit]
fn unit(v: C64) -> C64 {
    let a = v.norm();
    if a > 1e-30 {
        v / a
    } else {
        C64::new(0.0, 0.0)
    }
}

/// The streaming receiver of one frame type (spec section 5).
// [@ANCHOR: mercury_psk_rx]
pub struct Rx<'a> {
    m: &'a Psk,
    lpf: Vec<f64>,
    mf: Vec<f64>,
    smax: usize,
    mask: usize,
    /// Per carrier: the mixed input ring (LPF_N), the decimated ring (mf length), and the z, d, d4 series (power of two rings).
    u: Vec<Vec<C64>>,
    y: Vec<Vec<C64>>,
    zr: Vec<Vec<C64>>,
    dr: Vec<Vec<C64>>,
    d4: Vec<Vec<C64>>,
    nco: [C64; 3],
    nrot: [C64; 3],
    qa: Vec<Vec<C64>>,
    q4: Vec<Vec<C64>>,
    np: f64,
    nd: f64,
    upos: usize,
    nin: u64,
    ny: u64,
    zn: i64,
    next_t: i64,
    best: f64,
    best_t: i64,
    seed: u16,
    accept_plain: bool,
}

impl<'a> Rx<'a> {
    // [@ANCHOR: mercury_psk_rx_new]
    pub fn new(m: &'a Psk) -> Rx<'a> {
        let (lv, lay) = (m.lv, &m.lay);
        let nc = lay.nc;
        let mf = {
            let mut p = pulse(RSPS);
            let sum: f64 = p.iter().sum();
            p.iter_mut().for_each(|v| *v /= sum);
            p
        };
        let nmf = mf.len();
        // Decimating filter: half the closest carrier spacing, at most 350 Hz.
        let sp = (1..nc)
            .map(|c| lv.fc[c] - lv.fc[c - 1])
            .fold(f64::MAX, f64::min);
        let mut fcut = sp / 2.0 / FS;
        if fcut * FS > 350.0 {
            fcut = 350.0 / FS;
        }
        let mut lpf: Vec<f64> = (0..LPF_N)
            .map(|i| {
                let n = i as f64 - (LPF_N - 1) as f64 / 2.0;
                let h = if n == 0.0 {
                    2.0 * fcut
                } else {
                    (2.0 * PI * fcut * n).sin() / (PI * n)
                };
                h * (0.54 - 0.46 * (2.0 * PI * i as f64 / (LPF_N - 1) as f64).cos())
            })
            .collect();
        let hs: f64 = lpf.iter().sum();
        lpf.iter_mut().for_each(|v| *v /= hs);
        let smax = lay.st.iter().map(|s| s / DEC).max().unwrap();
        let need = (lv.nsym + 4) * RSPS + smax + 2 * RX_LAG as usize + 8;
        let mut sz = 1;
        while sz < need {
            sz <<= 1;
        }
        let (mut qa, mut q4) = (
            vec![vec![C64::new(0.0, 0.0); lv.nsym]; nc],
            vec![vec![C64::new(0.0, 0.0); lv.nsym]; nc],
        );
        let (mut np, mut nd) = (0f64, 0f64);
        for c in 0..nc {
            for k in 1..lv.nsym {
                let q = lay.ph[c][k] * lay.ph[c][k - 1].conj();
                let q2 = q * q;
                qa[c][k] = q;
                q4[c][k] = q2 * q2;
                if lay.pil[c][k] {
                    np += 1.0;
                } else {
                    nd += 1.0;
                }
            }
        }
        let zero = C64::new(0.0, 0.0);
        let mut rx = Rx {
            m,
            lpf,
            mf,
            smax,
            mask: sz - 1,
            u: vec![vec![zero; LPF_N]; nc],
            y: vec![vec![zero; nmf]; nc],
            zr: vec![vec![zero; sz]; nc],
            dr: vec![vec![zero; sz]; nc],
            d4: vec![vec![zero; sz]; nc],
            nco: [C64::new(1.0, 0.0); 3],
            nrot: [C64::new(1.0, 0.0); 3],
            qa,
            q4,
            np,
            nd,
            upos: 0,
            nin: 0,
            ny: 0,
            zn: 0,
            next_t: RSPS as i64,
            best: -1.0,
            best_t: -1,
            seed: 0,
            accept_plain: true,
        };
        rx.reset();
        rx
    }

    /// The session CRC seed; `accept_plain` also takes an unseeded CRC. Seed 0 takes the plain CRC only.
    pub fn set_seed(&mut self, seed: u16, accept_plain: bool) {
        self.seed = seed;
        self.accept_plain = accept_plain;
    }

    /// Drop what is held.
    // [@ANCHOR: mercury_psk_rx_reset]
    pub fn reset(&mut self) {
        let lv = self.m.lv;
        let zero = C64::new(0.0, 0.0);
        for c in 0..self.m.lay.nc {
            self.nco[c] = C64::new(1.0, 0.0);
            self.nrot[c] = C64::from_polar(1.0, -2.0 * PI * lv.fc[c] / FS);
            self.u[c].iter_mut().for_each(|v| *v = zero);
            self.y[c].iter_mut().for_each(|v| *v = zero);
        }
        self.nin = 0;
        self.ny = 0;
        self.zn = 0;
        self.upos = 0;
        self.next_t = RSPS as i64;
        self.best = -1.0;
        self.best_t = -1;
    }

    /// Feed audio; every frame that decodes is returned.
    // [@ANCHOR: mercury_psk_rx_feed]
    pub fn feed(&mut self, input: &[i16]) -> Vec<Decoded> {
        let nc = self.m.lay.nc;
        let nmf = self.mf.len();
        let mut out = Vec::new();
        for &s in input {
            let x = s as f64;
            let p = self.upos;
            for c in 0..nc {
                self.u[c][p] = self.nco[c] * x;
                self.nco[c] *= self.nrot[c];
            }
            self.upos = (p + 1) % LPF_N;
            self.nin += 1;
            if self.nin & 1023 == 0 {
                for c in 0..nc {
                    self.nco[c] /= self.nco[c].norm();
                }
            }
            // an output every DEC samples, once the filter is full
            if self.nin < LPF_N as u64 || !(self.nin - LPF_N as u64).is_multiple_of(DEC as u64) {
                continue;
            }
            let yp = (self.ny % nmf as u64) as usize;
            for c in 0..nc {
                let mut a = C64::new(0.0, 0.0);
                for t in 0..LPF_N {
                    a += self.u[c][(self.upos + t) % LPF_N] * self.lpf[t];
                }
                self.y[c][yp] = a;
            }
            self.ny += 1;
            if self.ny < nmf as u64 {
                continue;
            }
            let y0 = (self.ny % nmf as u64) as usize;
            for c in 0..nc {
                let mut a = C64::new(0.0, 0.0);
                for t in 0..nmf {
                    a += self.y[c][(y0 + t) % nmf] * self.mf[t];
                }
                let i = self.zn as usize & self.mask;
                self.zr[c][i] = a;
            }
            self.zn += 1;
            if let Some(d) = self.step() {
                out.push(d);
            }
        }
        out
    }

    fn z(&self, c: usize, i: i64) -> C64 {
        self.zr[c][i as usize & self.mask]
    }

    /// One z sample arrived: its products, and the search at the newest start that fits.
    // [@ANCHOR: mercury_psk_rx_step]
    fn step(&mut self) -> Option<Decoded> {
        let (lv, lay) = (self.m.lv, &self.m.lay);
        let r = RSPS as i64;
        let j = self.zn - 1;
        for c in 0..lay.nc {
            let v = if j >= r {
                unit(self.z(c, j) * self.z(c, j - r).conj())
            } else {
                C64::new(0.0, 0.0)
            };
            let v2 = v * v;
            self.dr[c][j as usize & self.mask] = v;
            self.d4[c][j as usize & self.mask] = v2 * v2;
        }
        let t = j - self.smax as i64 - (lv.nsym as i64 - 1) * r;
        if t < self.next_t {
            return None;
        }
        let (mut a, mut b) = (C64::new(0.0, 0.0), C64::new(0.0, 0.0));
        for c in 0..lay.nc {
            let b0 = t + (lay.st[c] / DEC) as i64;
            for k in 1..lv.nsym {
                let i = (b0 + k as i64 * r) as usize & self.mask;
                if lay.pil[c][k] {
                    a += self.dr[c][i] * self.qa[c][k];
                } else {
                    b += self.d4[c][i] * self.q4[c][k];
                }
            }
        }
        let chi = a.norm_sqr() / self.np + b.norm_sqr() / self.nd;
        if chi > self.best {
            self.best = chi;
            self.best_t = t;
        }
        if self.best < lv.chi_min || t < self.best_t + RX_LAG {
            if self.best < lv.chi_min && t > self.best_t + RX_LAG {
                self.best = -1.0;
                self.best_t = -1;
            }
            return None;
        }
        // a detection, not beaten for two symbols: decode it, and one sample either side for timing
        let mut got = None;
        for d in [0i64, -1, 1] {
            if let Some(x) = self.decode_at(self.best_t + d) {
                got = Some(x);
                break;
            }
        }
        self.next_t = if got.is_some() {
            self.best_t + lv.nsym as i64 * r
        } else {
            self.best_t + RX_LAG
        };
        self.best = -1.0;
        self.best_t = -1;
        got
    }

    /// Decode the frame whose carrier 0 symbol 0 is at z index `t` (spec section 5, "Decode at T").
    // [@ANCHOR: mercury_psk_decode_at]
    fn decode_at(&self, t: i64) -> Option<Decoded> {
        let (lv, lay) = (self.m.lv, &self.m.lay);
        let nc = lay.nc;
        let r = RSPS as i64;
        let mut ds = vec![vec![C64::new(0.0, 0.0); lv.nsym]; nc];
        let mut pw = vec![vec![0f64; lv.nsym]; nc];
        let mut acc = C64::new(0.0, 0.0);
        for c in 0..nc {
            let b0 = t + (lay.st[c] / DEC) as i64;
            pw[c][0] = self.z(c, b0).norm_sqr();
            for k in 1..lv.nsym {
                let a = self.z(c, b0 + k as i64 * r) * lay.ph[c][k];
                let b = self.z(c, b0 + (k as i64 - 1) * r) * lay.ph[c][k - 1];
                ds[c][k] = a * b.conj();
                pw[c][k] = a.norm_sqr();
                if lay.pil[c][k] {
                    acc += unit(ds[c][k]);
                }
            }
        }
        let rot = unit(acc.conj());
        let (mut g, mut ng) = (0f64, 0f64);
        for row in ds.iter_mut() {
            for v in row.iter_mut().skip(1) {
                *v *= rot;
                g += v.norm();
                ng += 1.0;
            }
        }
        g = g / ng + 1e-30;
        for (row, pr) in ds.iter_mut().zip(pw.iter_mut()) {
            for v in row.iter_mut().skip(1) {
                *v /= g;
            }
            for v in pr.iter_mut() {
                *v /= g;
            }
        }
        let (mut nm, mut s2) = (0usize, 0f64);
        for c in 0..nc {
            for k in 1..lv.nsym {
                if lay.pil[c][k] {
                    let q = ds[c][k].im;
                    let e = pw[c][k] + pw[c][k - 1];
                    if e > 1e-9 {
                        s2 += 2.0 * q * q / e;
                        nm += 1;
                    }
                }
            }
        }
        let mut s2 = if nm > 0 { s2 / nm as f64 } else { 1.0 };
        if s2 < 1e-4 {
            s2 = 1e-4;
        }
        let raw = (10.0 * (1.0 / s2).log10()) as f32;
        let mut llr = vec![0f32; self.m.n];
        const LCLIP: f64 = 5.0;
        for c in 0..nc {
            for k in 1..lv.nsym {
                let j = lay.cell[c][k];
                if j < 0 {
                    continue;
                }
                let j = j as usize;
                let nvk = s2 * (pw[c][k] + pw[c][k - 1]) + 1e-9;
                let amp = (pw[c][k] * pw[c][k - 1]).sqrt();
                let mut dv = [0f64; 4];
                for (v, d) in dv.iter_mut().enumerate() {
                    *d = (ds[c][k] - CST[v] * amp).norm_sqr();
                }
                let l0 = ((dv[2].min(dv[3]) - dv[0].min(dv[1])) / nvk).clamp(-LCLIP, LCLIP);
                let l1 = ((dv[1].min(dv[3]) - dv[0].min(dv[2])) / nvk).clamp(-LCLIP, LCLIP);
                llr[lay.perm[2 * j]] = l0 as f32;
                llr[lay.perm[2 * j + 1]] = l1 as f32;
            }
        }
        let bits = self.m.code.decode(&llr, 100)?;
        let nb = self.m.frame_bytes();
        let mut frame = vec![0u8; nb];
        for (i, b) in bits.iter().enumerate() {
            if *b != 0 {
                frame[i >> 3] |= 1 << (7 - (i & 7));
            }
        }
        let crc = crc16(&frame[..nb - 2]);
        let got = u16::from_be_bytes([frame[nb - 2], frame[nb - 1]]);
        let seeded = if self.seed != 0 && crc ^ self.seed == got {
            true
        } else if (self.seed == 0 || self.accept_plain) && crc == got {
            false
        } else {
            return None;
        };
        Some(Decoded {
            frame,
            seeded,
            raw_snr_db: raw,
            snr_db: burst_snr(raw),
            at: self.nin,
        })
    }
}

/// Number of data cells (for tests).
pub fn data_cells(lv: &'static Level) -> usize {
    Psk::new(lv).lay.ncell
}

#[cfg(test)]
#[path = "psk_tests.rs"]
mod tests;
