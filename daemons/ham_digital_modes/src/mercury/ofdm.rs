// SPDX-License-Identifier: AGPL-3.0-or-later

//! Mercury's OFDM data modes (the DATAC / QAM16 / DATAN families), written from `docs/references/MERCURY_SPEC_OFDM.md`: the burst
//! transmitter (code, interleaver, pilots, unique word, OFDM symbols, clipper, band-pass) and a receiver. Pure functions on
//! samples (8000 Hz, i16) so the modem core, the tests and the oracle tool share them. No audio device, no PTT.
//! Not a copy of codec2: the spec describes the waveform in our words; the code tables are data files.

// The relay binary reaches it through the modem core later; the tool and the tests use it now.
#![allow(dead_code)]

use rustfft::num_complex::Complex64 as C64;
use rustfft::FftPlanner;
use std::f64::consts::PI;

pub const FS: f64 = 8000.0;
/// Peak magnitude the clipper holds the complex signal to.
pub const PEAK: f64 = 16384.0;

const PILOTS: [i8; 64] = [
    -1, -1, 1, 1, -1, -1, -1, 1, -1, 1, -1, 1, 1, 1, 1, 1, 1, 1, 1, -1, -1, 1, -1, 1, -1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, -1, 1, 1, 1, 1, 1, -1, -1, -1, -1, -1, -1, 1, -1, 1, -1, 1, -1, -1, 1, -1,
    1, 1, 1, 1, -1, 1, -1, 1,
];
const UW24: [u8; 24] = [
    1, 1, 0, 0, 1, 0, 1, 0, 1, 1, 1, 1, 0, 0, 0, 0, 1, 1, 1, 1, 0, 0, 0, 0,
];

/// The 16 QAM points in units of 1/sqrt(5): a point is (re, im) = lattice coordinates over sqrt(5), index = the four bits.
const QAM16: [(i8, i8); 16] = [
    (1, 0),
    (2, 1),
    (2, -1),
    (3, 0),
    (0, -1),
    (-1, -2),
    (1, -2),
    (0, -3),
    (0, 1),
    (1, 2),
    (-1, 2),
    (0, 3),
    (-1, 0),
    (-2, -1),
    (-2, 1),
    (-3, 0),
];

/// One mode's parameters (spec section 2).
// [@ANCHOR: mercury_ofdm_mode]
pub struct Mode {
    pub name: &'static str,
    /// Mercury's `-m` index.
    pub index: u8,
    /// Data carriers.
    pub nc: usize,
    /// OFDM symbols per frame (the first is the pilot row).
    pub ns: usize,
    /// Frames per packet (burst body).
    pub np: usize,
    pub bps: usize,
    /// Symbol and cyclic prefix durations.
    pub ts: f64,
    pub tcp: f64,
    pub nuw: usize,
    /// Unique word: 16 or 24 bits copied at the start, and optionally again ending at the last bit.
    pub uw_len: usize,
    pub uw_tail: bool,
    pub code: &'static str,
    /// Transmit scaling, clipper drive before and gain after the filter.
    pub amp: f64,
    pub clip1: f64,
    pub clip2: f64,
    pub filter: &'static str,
    /// Centre the filter on the mean carrier frequency instead of 1500 Hz.
    pub centred: bool,
}

macro_rules! mode {
    ($n:expr, $i:expr, $nc:expr, $ns:expr, $np:expr, $bps:expr, $ts:expr, $tcp:expr, $nuw:expr, $ul:expr, $ut:expr, $code:expr, $amp:expr, $c1:expr, $c2:expr, $f:expr, $cen:expr) => {
        Mode {
            name: $n,
            index: $i,
            nc: $nc,
            ns: $ns,
            np: $np,
            bps: $bps,
            ts: $ts,
            tcp: $tcp,
            nuw: $nuw,
            uw_len: $ul,
            uw_tail: $ut,
            code: $code,
            amp: $amp,
            clip1: $c1,
            clip2: $c2,
            filter: $f,
            centred: $cen,
        }
    };
}

/// Every OFDM data mode (spec section 2). A mode is added by replacing its slot line with its row.
#[rustfmt::skip]
pub const MODES: &[Mode] = &[
    mode!("DATAC1", 0, 27, 5, 38, 2, 0.016, 0.006, 16, 16, false, "H_4096_8192_3d", 145e3, 2.7, 0.8, "filtP900S1100", false),
    //
    mode!("DATAC3", 1, 9, 5, 29, 2, 0.016, 0.006, 40, 24, true, "H_1024_2048_4f", 300e3, 2.2, 0.8, "filtP400S600", false),
    //
    mode!("DATAC0", 2, 9, 5, 4, 2, 0.016, 0.006, 32, 16, false, "H_128_256_5", 300e3, 2.2, 0.85, "filtP400S600", false),
    //
    mode!("DATAC4", 3, 4, 5, 47, 2, 0.016, 0.006, 32, 24, true, "H_1024_2048_4f", 600e3, 1.2, 1.0, "filtP200S400", true),
    //
    mode!("DATAC13", 4, 3, 5, 18, 2, 0.016, 0.006, 48, 24, true, "H_256_512_4", 750e3, 1.2, 1.0, "filtP200S400", true),
    //
    mode!("DATAC14", 5, 4, 5, 4, 2, 0.018, 0.005, 32, 24, true, "HRA_56_56", 600e3, 2.0, 1.0, "filtP200S400", true),
    //
    mode!("DATAC15", 7, 3, 5, 34, 2, 0.016, 0.006, 48, 24, true, "H_256_768_22", 750e3, 1.2, 1.0, "filtP200S400", true),
    //
    mode!("DATAC16", 8, 3, 5, 28, 2, 0.016, 0.006, 32, 24, true, "H_256_768_22", 750e3, 1.2, 1.0, "filtP200S400", true),
    //
    mode!("DATAC17", 9, 36, 8, 32, 2, 0.016, 0.004, 160, 24, true, "H_16200_9720", 145e3, 2.7, 0.8, "filtP1150S1350", false),
    //
    mode!("QAM16C2", 10, 36, 8, 16, 4, 0.016, 0.004, 168, 24, true, "H_16200_9720", 135e3, 2.0, 1.0, "filtP1150S1350", false),
    //
    mode!("DATAC17W", 13, 44, 8, 26, 2, 0.016, 0.004, 160, 24, true, "H_16200_9720", 145e3, 2.7, 0.8, "filtP1400S1600", false),
    //
    mode!("QAM16C2W", 14, 44, 8, 13, 4, 0.016, 0.004, 168, 24, true, "H_16200_9720", 135e3, 2.0, 1.0, "filtP1400S1600", false),
    //
    mode!("DATAN1", 15, 9, 8, 24, 2, 0.016, 0.004, 40, 24, false, "H_IRA_3072_2048", 300e3, 2.2, 0.8, "filtP400S600", false),
    //
    mode!("QAM16N1", 16, 9, 8, 12, 4, 0.016, 0.004, 40, 24, false, "H_IRA_3072_1536", 300e3, 2.2, 1.0, "filtP400S600", false),
    //
    mode!("QAM16N2", 17, 9, 8, 12, 4, 0.016, 0.004, 48, 24, false, "H_IRA_3072_2048", 300e3, 2.2, 1.0, "filtP400S600", false),
];

// [@ANCHOR: mercury_ofdm_mode_by_name]
pub fn mode_by_name(name: &str) -> Option<&'static Mode> {
    MODES.iter().find(|m| m.name.eq_ignore_ascii_case(name))
}

/// An accumulator (repeat-accumulate) LDPC code: parity bit p = parity bit p-1 XOR the information bits listed in row p.
// [@ANCHOR: mercury_ofdm_code]
pub struct Code {
    /// Information bits of the full code, parity bits of the full code.
    pub k: usize,
    pub npar: usize,
    rows: Vec<Vec<u16>>,
}

// [@ANCHOR: mercury_ofdm_code_text]
fn code_text(name: &str) -> &'static str {
    match name {
        "H_4096_8192_3d" => include_str!("data/mercury_ofdm_H_4096_8192_3d.txt"),
        "H_1024_2048_4f" => include_str!("data/mercury_ofdm_H_1024_2048_4f.txt"),
        "H_128_256_5" => include_str!("data/mercury_ofdm_H_128_256_5.txt"),
        "H_256_512_4" => include_str!("data/mercury_ofdm_H_256_512_4.txt"),
        "H_256_768_22" => include_str!("data/mercury_ofdm_H_256_768_22.txt"),
        "HRA_56_56" => include_str!("data/mercury_ofdm_HRA_56_56.txt"),
        "H_16200_9720" => include_str!("data/mercury_ofdm_H_16200_9720.txt"),
        "H_IRA_3072_1536" => include_str!("data/mercury_ofdm_H_IRA_3072_1536.txt"),
        "H_IRA_3072_2048" => include_str!("data/mercury_ofdm_H_IRA_3072_2048.txt"),
        "H_IRA_2172_1080" => include_str!("data/mercury_psk_H_IRA_2172_1080.txt"),
        "H_IRA_648_128" => include_str!("data/mercury_psk_H_IRA_648_128.txt"),
        _ => panic!("unknown code {name}"),
    }
}

impl Code {
    // [@ANCHOR: mercury_ofdm_code_new]
    pub fn new(name: &str) -> Code {
        let text = code_text(name);
        let head: Vec<usize> = text
            .lines()
            .find(|l| {
                l.strip_prefix("# ")
                    .is_some_and(|r| r.split_whitespace().next() == Some(name))
            })
            .unwrap()
            .split_whitespace()
            .skip(2)
            .map(|v| v.parse().unwrap())
            .collect();
        let (npar, len) = (head[0], head[2]);
        let rows: Vec<Vec<u16>> = text
            .lines()
            .filter(|l| !l.starts_with('#'))
            .map(|l| {
                l.split_whitespace()
                    .map(|v| v.parse::<u16>().unwrap())
                    .collect()
            })
            .collect();
        assert_eq!(rows.len(), npar);
        Code {
            k: len - npar,
            npar,
            rows,
        }
    }

    /// Parity bits for `info` (k bits, padded by the caller).
    // [@ANCHOR: mercury_ofdm_code_parity]
    pub fn parity(&self, info: &[u8]) -> Vec<u8> {
        let mut prev = 0u8;
        self.rows
            .iter()
            .map(|r| {
                for &i in r {
                    prev ^= info[i as usize];
                }
                prev
            })
            .collect()
    }

    /// Normalised min-sum (factor 0.75) over the full code. `llr` has k + npar entries, positive favours 0. Returns the k
    /// information bits when every check holds.
    // [@ANCHOR: mercury_ofdm_code_decode]
    pub fn decode(&self, llr: &[f32], max_iter: usize) -> Option<Vec<u8>> {
        let n = self.k + self.npar;
        // Check p covers its information bits, parity p and parity p-1.
        let mut cv: Vec<Vec<u32>> = Vec::with_capacity(self.npar);
        for (p, r) in self.rows.iter().enumerate() {
            let mut v: Vec<u32> = r.iter().map(|&i| i as u32).collect();
            v.push((self.k + p) as u32);
            if p > 0 {
                v.push((self.k + p - 1) as u32);
            }
            cv.push(v);
        }
        let mut cstart = Vec::with_capacity(self.npar + 1);
        let mut vvar: Vec<u32> = Vec::new();
        for v in &cv {
            cstart.push(vvar.len());
            vvar.extend_from_slice(v);
        }
        cstart.push(vvar.len());
        let mut vedges: Vec<Vec<u32>> = vec![Vec::new(); n];
        for (e, &v) in vvar.iter().enumerate() {
            vedges[v as usize].push(e as u32);
        }
        let mut m_vc: Vec<f32> = vvar.iter().map(|&v| llr[v as usize]).collect();
        let mut m_cv = vec![0f32; vvar.len()];
        let mut total = vec![0f32; n];
        for _ in 0..max_iter {
            for ci in 0..self.npar {
                let (a, b) = (cstart[ci], cstart[ci + 1]);
                let mut sign = 1.0f32;
                let (mut m1, mut m2) = (f32::MAX, f32::MAX);
                for &x in &m_vc[a..b] {
                    if x < 0.0 {
                        sign = -sign;
                    }
                    let ab = x.abs();
                    if ab < m1 {
                        m2 = m1;
                        m1 = ab;
                    } else if ab < m2 {
                        m2 = ab;
                    }
                }
                for k in a..b {
                    let x = m_vc[k];
                    let s = if x < 0.0 { -sign } else { sign };
                    let mag = if x.abs() <= m1 { m2 } else { m1 };
                    m_cv[k] = (0.75 * s * mag).clamp(-1e3, 1e3);
                }
            }
            for v in 0..n {
                let sum: f32 = llr[v] + vedges[v].iter().map(|&e| m_cv[e as usize]).sum::<f32>();
                total[v] = sum;
                for &e in &vedges[v] {
                    m_vc[e as usize] = (sum - m_cv[e as usize]).clamp(-1e3, 1e3);
                }
            }
            let ok = cv.iter().all(|row| {
                row.iter()
                    .fold(0u8, |p, &v| p ^ (total[v as usize] < 0.0) as u8)
                    == 0
            });
            if ok {
                return Some((0..self.k).map(|i| (total[i] < 0.0) as u8).collect());
            }
        }
        None
    }
}

/// The transmit band-pass prototype `name` (low-pass taps at 8000 Hz) from the data file.
// [@ANCHOR: mercury_ofdm_filter_taps]
fn filter_taps(name: &str) -> Vec<f64> {
    let text = include_str!("data/mercury_ofdm_filters.txt");
    let mut it = text
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty());
    while let Some(h) = it.next() {
        let mut w = h.split_whitespace();
        let (n, len) = (
            w.next().unwrap(),
            w.next().unwrap().parse::<usize>().unwrap(),
        );
        if n == name {
            return it.take(len).map(|v| v.trim().parse().unwrap()).collect();
        }
        for _ in 0..len {
            it.next();
        }
    }
    panic!("unknown filter {name}");
}

// [@ANCHOR: mercury_ofdm_next_prime]
fn next_prime(mut x: usize) -> usize {
    loop {
        x += 1;
        if (2..x).all(|d| !x.is_multiple_of(d)) {
            return x;
        }
    }
}

/// Golden prime interleaver: symbol i goes to position (b i) mod n, b the prime after floor(n / 1.62).
// [@ANCHOR: mercury_ofdm_interleave_map]
pub fn interleave_map(n: usize) -> Vec<usize> {
    let b = next_prime((n as f64 / 1.62).floor() as usize);
    (0..n).map(|i| (b * i) % n).collect()
}

/// exp(+j 2 pi i / m) for i = 0 .. m - 1.
// [@ANCHOR: mercury_ofdm_twiddles]
fn twiddles(m: usize) -> Vec<C64> {
    (0..m)
        .map(|i| C64::from_polar(1.0, 2.0 * PI * i as f64 / m as f64))
        .collect()
}

// [@ANCHOR: mercury_ofdm_qpsk_point]
fn qpsk_point(v: usize) -> C64 {
    [
        C64::new(1.0, 0.0),
        C64::new(0.0, 1.0),
        C64::new(0.0, -1.0),
        C64::new(-1.0, 0.0),
    ][v]
}

// [@ANCHOR: mercury_ofdm_qam_point]
fn qam_point(v: usize) -> C64 {
    let s = 5f64.sqrt();
    C64::new(QAM16[v].0 as f64 / s, QAM16[v].1 as f64 / s)
}

// [@ANCHOR: mercury_ofdm_point]
fn point(bps: usize, v: usize) -> C64 {
    if bps == 2 {
        qpsk_point(v)
    } else {
        qam_point(v)
    }
}

/// The derived sizes and tables of one mode.
// [@ANCHOR: mercury_ofdm_geometry_sizes]
pub struct Geometry {
    pub m: usize,
    pub ncp: usize,
    pub sps: usize,
    pub spf: usize,
    pub bits_per_frame: usize,
    pub bits_per_packet: usize,
    pub coded_bits: usize,
    pub data_bits: usize,
    pub nlower: i64,
    pub uw_bits: Vec<u8>,
    pub uw_sym_at: Vec<usize>,
}

impl Mode {
    // [@ANCHOR: mercury_ofdm_geometry]
    pub fn geometry(&self, code: &Code) -> Geometry {
        let m = (FS * self.ts).round() as usize;
        let ncp = (FS * self.tcp).round() as usize;
        let bits_per_frame = (self.ns - 1) * self.nc * self.bps;
        let bits_per_packet = self.np * bits_per_frame;
        let rs = 1.0 / self.ts;
        let nlower = ((1500.0 / rs - self.nc as f64 / 2.0).round() - 1.0) as i64;
        let mut uw_bits = vec![0u8; self.nuw];
        uw_bits[..self.uw_len].copy_from_slice(&UW24[..self.uw_len]);
        if self.uw_tail {
            let at = self.nuw - self.uw_len;
            uw_bits[at..].copy_from_slice(&UW24[..self.uw_len]);
        }
        let nuwsyms = self.nuw / self.bps;
        let per_frame_syms = (self.ns - 1) * self.nc;
        let mut step = self.nc + 1;
        if nuwsyms * step / self.bps >= self.np * per_frame_syms {
            step = self.nc - 1;
        }
        let uw_sym_at = (0..nuwsyms).map(|i| (i + 1) * step / self.bps).collect();
        Geometry {
            m,
            ncp,
            sps: m + ncp,
            spf: self.ns * (m + ncp),
            bits_per_frame,
            bits_per_packet,
            coded_bits: bits_per_packet - self.nuw,
            data_bits: bits_per_packet - self.nuw - code.npar,
            nlower,
            uw_bits,
            uw_sym_at,
        }
    }

    /// Frame bytes handed to the modem, CRC included.
    // [@ANCHOR: mercury_ofdm_frame_bytes]
    pub fn frame_bytes(&self) -> usize {
        let code = Code::new(self.code);
        self.geometry(&code).data_bits / 8
    }
}

/// A fixed test payload for a mode: byte i is (7 i + 3) mod 256.
// [@ANCHOR: mercury_ofdm_test_payload]
pub fn test_payload(mode: &Mode) -> Vec<u8> {
    (0..mode.frame_bytes() - 2)
        .map(|i| (i * 7 + 3) as u8)
        .collect()
}

/// 32 samples of a burst at evenly spaced positions, to pin a waveform in tests (a few least significant bits of slack
/// absorb the last-place differences of other platforms' sine and cosine). An empty burst gives 32 zeros.
// [@ANCHOR: mercury_ofdm_fingerprint]
pub fn fingerprint(x: &[i16]) -> Vec<i16> {
    if x.is_empty() {
        return vec![0; 32];
    }
    (0..32).map(|i| x[i * (x.len() - 1) / 31]).collect()
}

/// Frame check of a mode's frame: payload plus CRC-16 (spec of the MFSK part, section 5), seed XORed in.
// [@ANCHOR: mercury_ofdm_make_frame]
pub fn make_frame(mode: &Mode, payload: &[u8], seed: u16) -> Vec<u8> {
    let n = mode.frame_bytes();
    let mut f = payload.to_vec();
    f.resize(n - 2, 0);
    let c = crate::mercury::mfsk::crc16(&f) ^ seed;
    f.push((c >> 8) as u8);
    f.push(c as u8);
    f
}

/// The unit that builds a burst: the code tables and the filter state (which carries across bursts, as the radio's does).
// [@ANCHOR: mercury_ofdm_tx]
pub struct Tx {
    pub mode: &'static Mode,
    pub code: Code,
    pub g: Geometry,
    taps: Vec<C64>,
    hist: Vec<C64>,
    tw: Vec<C64>,
}

impl Tx {
    // [@ANCHOR: mercury_ofdm_tx_new]
    pub fn new(mode: &'static Mode) -> Tx {
        let code = Code::new(mode.code);
        let g = mode.geometry(&code);
        let h = filter_taps(mode.filter);
        let rs = 1.0 / mode.ts;
        let centre = if mode.centred {
            // Mean of the carrier frequencies, the two edge columns included.
            rs * (g.nlower as f64 + (mode.nc as f64 + 1.0) / 2.0)
        } else {
            1500.0
        };
        let d = (h.len() as f64 - 1.0) / 2.0;
        let taps = h
            .iter()
            .enumerate()
            .map(|(i, &c)| C64::from_polar(c, 2.0 * PI * centre / FS * (i as f64 - d)))
            .collect();
        let hist = vec![C64::new(0.0, 0.0); h.len()];
        let tw = twiddles(g.m);
        Tx {
            mode,
            code,
            g,
            taps,
            hist,
            tw,
        }
    }

    /// The pilot row, the data symbols of every row, each OFDM symbol with its cyclic prefix. `syms` are the packet's
    /// constellation points in transmission order (rows after the pilot row, carriers 1..=nc).
    // [@ANCHOR: mercury_ofdm_ofdm]
    fn ofdm(&self, nframes: usize, syms: &[C64]) -> Vec<C64> {
        let (nc, ns, m, ncp) = (self.mode.nc, self.mode.ns, self.g.m, self.g.ncp);
        let mut out = Vec::with_capacity(nframes * self.g.spf);
        let tw = &self.tw;
        let mut s = 0;
        for r in 0..nframes * ns {
            let mut row = vec![C64::new(0.0, 0.0); nc + 2];
            if r % ns == 0 {
                for c in 1..=nc {
                    row[c] = C64::new(PILOTS[c] as f64, 0.0);
                }
            } else {
                for cell in &mut row[1..=nc] {
                    *cell = syms[s];
                    s += 1;
                }
            }
            let body: Vec<C64> = (0..m)
                .map(|n| {
                    let mut a = C64::new(0.0, 0.0);
                    for (c, v) in row.iter().enumerate() {
                        if v.re != 0.0 || v.im != 0.0 {
                            a += *v
                                * tw[((self.g.nlower + c as i64).rem_euclid(m as i64) as usize
                                    * n)
                                    % m];
                        }
                    }
                    a / m as f64
                })
                .collect();
            out.extend_from_slice(&body[m - ncp..]);
            out.extend_from_slice(&body);
        }
        out
    }

    /// Scale, clip, band-pass, clip: the transmit chain applied to one stretch of complex samples.
    // [@ANCHOR: mercury_ofdm_chain]
    fn chain(&mut self, x: &mut [C64]) {
        for v in x.iter_mut() {
            *v *= self.mode.amp * self.mode.clip1;
        }
        clip(x);
        let nt = self.taps.len();
        for v in x.iter_mut() {
            self.hist.rotate_left(1);
            self.hist[nt - 1] = *v;
            let mut a = C64::new(0.0, 0.0);
            for k in 0..nt {
                a += self.hist[nt - 1 - k] * self.taps[k];
            }
            *v = a * self.mode.clip2;
        }
        clip(x);
    }

    // [@ANCHOR: mercury_ofdm_known_frame]
    fn known_frame(&self, seed: u64) -> Vec<C64> {
        // One frame of random-looking symbols from the 15 bit generator of spec section 5.
        let bits = lcg_bits(seed, self.g.bits_per_frame);
        let syms: Vec<C64> = bits
            .chunks(self.mode.bps)
            .map(|b| point(self.mode.bps, b.iter().fold(0, |a, &x| a * 2 + x as usize)))
            .collect();
        self.ofdm(1, &syms)
    }

    /// The preamble (seed 2) or postamble (seed 3) as the ideal, unclipped complex signal.
    // [@ANCHOR: mercury_ofdm_known_symbols]
    pub fn known_symbols(&self, post: bool) -> Vec<C64> {
        self.known_frame(if post { 3 } else { 2 })
    }

    /// The packet's constellation points for a frame (payload plus CRC): code, map, interleave, unique word.
    // [@ANCHOR: mercury_ofdm_tx_packet_symbols]
    pub fn packet_symbols(&self, frame: &[u8]) -> Vec<C64> {
        let g = &self.g;
        assert_eq!(frame.len() * 8, g.data_bits);
        let mut info: Vec<u8> = frame
            .iter()
            .flat_map(|b| (0..8).map(move |i| (b >> (7 - i)) & 1))
            .collect();
        info.resize(self.code.k, 1);
        let parity = self.code.parity(&info);
        let mut cw: Vec<u8> = info[..g.data_bits].to_vec();
        cw.extend_from_slice(&parity);
        let bps = self.mode.bps;
        let pts: Vec<C64> = cw
            .chunks(bps)
            .map(|b| point(bps, b.iter().fold(0, |a, &x| a * 2 + x as usize)))
            .collect();
        let map = interleave_map(pts.len());
        let mut inter = vec![C64::new(0.0, 0.0); pts.len()];
        for (i, p) in pts.iter().enumerate() {
            inter[map[i]] = *p;
        }
        let uw: Vec<C64> = g
            .uw_bits
            .chunks(bps)
            .map(|b| point(bps, b.iter().fold(0, |a, &x| a * 2 + x as usize)))
            .collect();
        let mut out = Vec::with_capacity(g.bits_per_packet / bps);
        let (mut u, mut p) = (0, 0);
        for s in 0..g.bits_per_packet / bps {
            if u < uw.len() && s == g.uw_sym_at[u] {
                out.push(uw[u]);
                u += 1;
            } else {
                out.push(inter[p]);
                p += 1;
            }
        }
        out
    }

    /// The whole burst for one frame: preamble, packet, postamble, as the 16 bit samples Mercury hands to its sound device
    /// (before its output gain).
    // [@ANCHOR: mercury_ofdm_tx_burst]
    pub fn burst(&mut self, frame: &[u8]) -> Vec<i16> {
        let mut pre = self.known_symbols(false);
        let mut body = self.ofdm(self.mode.np, &self.packet_symbols(frame));
        let mut post = self.known_symbols(true);
        let mut out = Vec::new();
        for part in [&mut pre, &mut body, &mut post] {
            // Preamble, packet and postamble pass through the same chain, one after the other.
            self.chain(part);
            out.extend(part.iter().map(|v| v.re as i16));
        }
        out
    }
}

// [@ANCHOR: mercury_ofdm_clip]
fn clip(x: &mut [C64]) {
    for v in x.iter_mut() {
        let a = v.norm();
        if a > PEAK {
            *v *= PEAK / a;
        }
    }
}

/// The bits of the 15 bit generator `seed = (1103515245 seed + 12345) mod 32768`, a bit being set when the value exceeds 16384.
// [@ANCHOR: mercury_ofdm_lcg_bits]
fn lcg_bits(mut seed: u64, n: usize) -> Vec<u8> {
    (0..n)
        .map(|_| {
            seed = (1103515245u64.wrapping_mul(seed).wrapping_add(12345)) % 32768;
            (seed > 16384) as u8
        })
        .collect()
}

/// Correction of `Tx::snr3k` for the channel estimate's own noise (dB).
const SNR_CAL_DB: f64 = 1.0;

/// How many pilot rows beyond the two that bracket a frame the channel estimate also uses, on each side.
const CHANNEL_WINDOW: usize = 1;

/// The channel of carrier `c` at `u` frames after pilot row `p`: a least squares line through the pilot rows p - 1 .. p + 2
/// (fewer at the ends of the burst), which averages the noise of four pilots instead of two.
// [@ANCHOR: mercury_ofdm_channel_at]
fn channel_at(pilot_h: &[Vec<C64>], c: usize, p: usize, u: f64) -> C64 {
    let (lo, hi) = (
        p.saturating_sub(CHANNEL_WINDOW),
        (p + 1 + CHANNEL_WINDOW).min(pilot_h.len() - 1),
    );
    let n = (hi - lo + 1) as f64;
    let (mut st, mut stt) = (0.0, 0.0);
    let (mut sh, mut sth) = (C64::new(0.0, 0.0), C64::new(0.0, 0.0));
    for (i, row) in pilot_h.iter().enumerate().take(hi + 1).skip(lo) {
        let x = i as f64;
        st += x;
        stt += x * x;
        sh += row[c];
        sth += row[c] * x;
    }
    let b = (sth * n - sh * st) / (n * stt - st * st);
    let a = (sh - b * st) / n;
    a + b * (p as f64 + u)
}

/// What a receiver found: the frame (payload plus CRC), where the burst starts and its frequency offset.
// [@ANCHOR: mercury_ofdm_decoded]
pub struct Decoded {
    pub frame: Vec<u8>,
    pub start: usize,
    pub offset_hz: f64,
    /// Estimated SNR in 3 kHz, dB (`Tx::snr3k`), what a poll's SNR code carries.
    pub snr_db: f32,
}

/// The analytic signal of a real signal, whole buffer, by FFT.
// [@ANCHOR: mercury_ofdm_analytic]
fn analytic(x: &[f64]) -> Vec<C64> {
    let n = x.len();
    let mut p = FftPlanner::<f64>::new();
    let (f, inv) = (p.plan_fft_forward(n), p.plan_fft_inverse(n));
    let mut a: Vec<C64> = x.iter().map(|&v| C64::new(v, 0.0)).collect();
    f.process(&mut a);
    for (k, v) in a.iter_mut().enumerate() {
        if k == 0 || (n.is_multiple_of(2) && k == n / 2) {
            continue;
        }
        if k < n.div_ceil(2) {
            *v *= 2.0;
        } else {
            *v = C64::new(0.0, 0.0);
        }
    }
    inv.process(&mut a);
    a.iter().map(|v| v / n as f64).collect()
}

impl Tx {
    /// Receiver: finds the burst by correlating with the known preamble over a range of dial offsets, then reads the frame.
    /// `seed` is the session CRC seed; `accept_plain` also accepts a frame with the plain CRC.
    // [@ANCHOR: mercury_ofdm_demodulate]
    pub fn demodulate(&self, samples: &[i16], seed: u16, accept_plain: bool) -> Option<Decoded> {
        let x: Vec<f64> = samples.iter().map(|&v| v as f64).collect();
        let a = analytic(&x);
        for (t0, f0) in self.acquire(&a) {
            if let Some(d) = self.read(&a, t0, f0, seed, accept_plain) {
                return Some(d);
            }
        }
        None
    }

    /// Up to three candidate (start, dial offset) pairs, best first.
    // [@ANCHOR: mercury_ofdm_acquire]
    fn acquire(&self, a: &[C64]) -> Vec<(usize, f64)> {
        let pre = self.known_symbols(false);
        let n = a.len();
        if n < pre.len() * 2 {
            return Vec::new();
        }
        let size = (n + pre.len()).next_power_of_two();
        let mut planner = FftPlanner::<f64>::new();
        let (fwd, inv) = (
            planner.plan_fft_forward(size),
            planner.plan_fft_inverse(size),
        );
        let mut spec = vec![C64::new(0.0, 0.0); size];
        spec[..n].copy_from_slice(a);
        fwd.process(&mut spec);
        // Keep the mode's band only, with a margin for the dial offset.
        let rs = 1.0 / self.mode.ts;
        let (lo, hi) = (
            (self.g.nlower as f64 - 1.0) * rs - 150.0,
            (self.g.nlower as f64 + self.mode.nc as f64 + 2.0) * rs + 150.0,
        );
        for (k, v) in spec.iter_mut().enumerate() {
            let f = k as f64 * FS / size as f64;
            if f < lo || f > hi {
                *v = C64::new(0.0, 0.0);
            }
        }
        let mut filt = spec.clone();
        inv.process(&mut filt);
        let filt: Vec<C64> = filt[..n].iter().map(|v| v / size as f64).collect();
        let mut fsp = vec![C64::new(0.0, 0.0); size];
        fsp[..n].copy_from_slice(&filt);
        fwd.process(&mut fsp);
        // Window energy by prefix sums.
        let mut pre_e = vec![0.0f64; n + 1];
        for i in 0..n {
            pre_e[i + 1] = pre_e[i] + filt[i].norm_sqr();
        }
        let ep: f64 = pre.iter().map(|v| v.norm_sqr()).sum();
        let l = pre.len();
        let nt = n - l + 1;
        let mut best = vec![(0.0f64, 0.0f64); nt]; // per start: (score, offset)
        let step = 3.0;
        let mut f = -100.0;
        while f <= 100.0 {
            // c[t] = sum_i filt[t+i] conj(h[i]) = IFFT(F conj(H)), h the preamble shifted by the trial offset.
            let mut prod = vec![C64::new(0.0, 0.0); size];
            let mut qc = vec![C64::new(0.0, 0.0); size];
            for i in 0..l {
                qc[i] = pre[i] * C64::from_polar(1.0, 2.0 * PI * f * i as f64 / FS);
            }
            fwd.process(&mut qc);
            for k in 0..size {
                prod[k] = fsp[k] * qc[k].conj();
            }
            inv.process(&mut prod);
            for t in 0..nt {
                let e = pre_e[t + l] - pre_e[t];
                if e > 0.0 {
                    let sc = (prod[t] / size as f64).norm_sqr() / (e * ep);
                    if sc > best[t].0 {
                        best[t] = (sc, f);
                    }
                }
            }
            f += step;
        }
        // Peaks at least one frame apart.
        let mut order: Vec<usize> = (0..nt).collect();
        order.sort_by(|&x, &y| best[y].0.partial_cmp(&best[x].0).unwrap());
        let mut out: Vec<(usize, f64)> = Vec::new();
        for t in order {
            if best[t].0 < 0.02 || out.len() >= 3 {
                break;
            }
            if out.iter().all(|&(u, _)| u.abs_diff(t) > l) {
                out.push((t, best[t].1));
            }
        }
        out
    }

    /// DFT of the symbol row `row` (rows counted from the burst start `t0`) at the nc + 2 carrier columns.
    // [@ANCHOR: mercury_ofdm_row_dft]
    fn row_dft(&self, a: &[C64], t0: usize, row: usize) -> Option<Vec<C64>> {
        let (m, ncp, sps) = (self.g.m, self.g.ncp, self.g.sps);
        let st = (t0 + row * sps + ncp).checked_sub(ncp / 2)?;
        if st + m > a.len() {
            return None;
        }
        let w = &a[st..st + m];
        let tw = &self.tw;
        Some(
            (0..self.mode.nc + 2)
                .map(|c| {
                    let k = (self.g.nlower + c as i64).rem_euclid(m as i64) as usize;
                    let mut acc = C64::new(0.0, 0.0);
                    for (n, v) in w.iter().enumerate() {
                        acc += *v * tw[(k * n) % m].conj();
                    }
                    acc
                })
                .collect(),
        )
    }

    /// The channel seen at each pilot row of the burst at `t0` (preamble, packet frames, postamble), per data carrier.
    // [@ANCHOR: mercury_ofdm_pilot_rows]
    fn pilot_rows(&self, rot: &[C64], t0: usize) -> Option<Vec<Vec<C64>>> {
        let (ns, np, nc) = (self.mode.ns, self.mode.np, self.mode.nc);
        (0..np + 2)
            .map(|j| {
                let y = self.row_dft(rot, t0, j * ns)?;
                Some((1..=nc).map(|c| y[c] * PILOTS[c] as f64).collect())
            })
            .collect()
    }

    /// Equalised data points of the packet at `t0` in transmission order, each with its channel gain.
    // [@ANCHOR: mercury_ofdm_equalised]
    fn equalised(&self, rot: &[C64], t0: usize, pilot_h: &[Vec<C64>]) -> Option<Vec<(C64, f64)>> {
        let (ns, np, nc) = (self.mode.ns, self.mode.np, self.mode.nc);
        let mut syms: Vec<(C64, f64)> = Vec::with_capacity(self.g.bits_per_packet / self.mode.bps);
        for j in 0..np {
            for r in 1..ns {
                let y = self.row_dft(rot, t0, (j + 1) * ns + r)?;
                let u = r as f64 / ns as f64;
                for c in 0..nc {
                    let h = channel_at(pilot_h, c, j + 1, u);
                    let hh = h.norm_sqr().max(1e-12);
                    syms.push((y[c + 1] * h.conj() / hh, hh));
                }
            }
        }
        Some(syms)
    }

    /// Reads the packet of a burst found at `t0` with dial offset `f0`.
    // [@ANCHOR: mercury_ofdm_read]
    fn read(
        &self,
        a: &[C64],
        t0: usize,
        f0: f64,
        seed: u16,
        accept_plain: bool,
    ) -> Option<Decoded> {
        let mode = self.mode;
        let (ns, np, nc, bps) = (mode.ns, mode.np, mode.nc, mode.bps);
        let rows_total = (np + 2) * ns;
        if t0 + rows_total * self.g.sps > a.len() + self.g.sps {
            return None;
        }
        let mut f = f0;
        let mut pilot_h: Vec<Vec<C64>> = Vec::new();
        let mut rot: Vec<C64> = Vec::new();
        for pass in 0..3 {
            rot = a
                .iter()
                .enumerate()
                .map(|(i, v)| *v * C64::from_polar(1.0, -2.0 * PI * f * i as f64 / FS))
                .collect();
            pilot_h = self.pilot_rows(&rot, t0)?;
            if pass == 2 {
                break;
            }
            // Residual dial offset from the phase advance between consecutive pilot rows.
            let mut acc = C64::new(0.0, 0.0);
            for j in 0..np + 1 {
                for (a, b) in pilot_h[j].iter().zip(&pilot_h[j + 1]).take(nc) {
                    acc += a.conj() * *b;
                }
            }
            f += acc.arg() / (2.0 * PI * (ns * self.g.sps) as f64 / FS);
        }
        let syms = self.equalised(&rot, t0, &pilot_h)?;
        // Payload symbols: everything but the unique word positions.
        let mut is_uw = vec![false; syms.len()];
        for &i in &self.g.uw_sym_at {
            is_uw[i] = true;
        }
        let payload: Vec<(C64, f64)> = syms
            .iter()
            .enumerate()
            .filter(|(i, _)| !is_uw[*i])
            .map(|(_, v)| *v)
            .collect();
        let map = interleave_map(payload.len());
        let mut var = 0.0;
        let nsym = payload.len();
        let pts: Vec<C64> = (0..1usize << bps).map(|v| point(bps, v)).collect();
        // Noise power per unit of channel gain, from the distance to the nearest constellation point.
        for &(x, hh) in &payload {
            let d = pts
                .iter()
                .map(|p| (x - p).norm_sqr())
                .fold(f64::MAX, f64::min);
            var += d * hh;
        }
        let nv = (var / nsym as f64).max(0.05);
        let mut llr = vec![0f32; self.code.k + self.code.npar];
        let data_bits = self.g.data_bits;
        for (i, &m) in map.iter().enumerate() {
            let (x, hh) = payload[m];
            for b in 0..bps {
                let (mut d0, mut d1) = (f64::MAX, f64::MAX);
                for (v, p) in pts.iter().enumerate() {
                    let d = (x - p).norm_sqr();
                    if (v >> (bps - 1 - b)) & 1 == 0 {
                        d0 = d0.min(d);
                    } else {
                        d1 = d1.min(d);
                    }
                }
                let bit = i * bps + b;
                let l = ((d1 - d0) * hh / nv) as f32;
                // Codeword bit position: data bits first, then parity after the code's unused (known 1) information bits.
                let pos = if bit < data_bits {
                    bit
                } else {
                    bit - data_bits + self.code.k
                };
                llr[pos] = l;
            }
        }
        for v in llr.iter_mut().take(self.code.k).skip(data_bits) {
            *v = -1000.0;
        }
        let info = self.code.decode(&llr, 100)?;
        let frame: Vec<u8> = (0..data_bits / 8)
            .map(|i| (0..8).fold(0u8, |acc, b| (acc << 1) | info[i * 8 + b]))
            .collect();
        let n = frame.len();
        let want = crate::mercury::mfsk::crc16(&frame[..n - 2]);
        let got = ((frame[n - 2] as u16) << 8) | frame[n - 1] as u16;
        if got == want ^ seed || (accept_plain && got == want) {
            let snr_db = self.snr3k(&syms, &frame).unwrap_or(f32::NAN);
            Some(Decoded {
                frame,
                start: t0,
                offset_hz: f,
                snr_db,
            })
        } else {
            None
        }
    }
}

impl Tx {
    /// SNR in 3 kHz (dB) of a decoded packet from what was sent: the frame's burst is built again (clipper and filter included, so
    /// their distortion is part of the signal, not of the noise) and read through the same equaliser, and each received point is
    /// compared with the one read from it. Signal is the channel gain of each carrier, noise the gain times the distance; their ratio
    /// per carrier, times the nc carriers in 3 kHz of bins one symbol rate wide, is the SNR in 3 kHz. The pilots' channel estimate
    /// carries noise of its own, which reads as about 1 dB more noise in every mode; `SNR_CAL_DB` takes it out (fitted on white noise
    /// from -5 to +30 dB in DATAC13, DATAC1, DATAC3, QAM16C2 and DATAC17). Clamped to -30 .. +60 dB.
    // [@ANCHOR: mercury_ofdm_snr3k]
    fn snr3k(&self, syms: &[(C64, f64)], frame: &[u8]) -> Option<f32> {
        let clean: Vec<f64> = Tx::new(self.mode)
            .burst(frame)
            .iter()
            .map(|&v| f64::from(v))
            .collect();
        let a = analytic(&clean);
        // the transmit filter delays the burst by half its length
        let t0 = self.taps.len() / 2;
        let sent = self.equalised(&a, t0, &self.pilot_rows(&a, t0)?)?;
        let (mut sig, mut noise) = (0.0, 0.0);
        for (&(y, hh), &(x, _)) in syms.iter().zip(&sent) {
            sig += hh * x.norm_sqr();
            noise += hh * (y - x).norm_sqr();
        }
        let ratio = sig / noise.max(sig * 1e-9).max(1e-30);
        let carriers = self.mode.nc as f64 / self.mode.ts / 3000.0;
        Some((10.0 * (ratio * carriers).max(1e-3).log10() + SNR_CAL_DB).clamp(-30.0, 60.0) as f32)
    }
}

#[cfg(test)]
#[path = "ofdm_tests.rs"]
mod tests;
