// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Mercury MFSK floor mode (32 tones, 100 byte frame) written from `docs/references/MERCURY_PROTOCOL_SPEC.md`: frame check, LDPC
//! code, interleaver, burst modulator and demodulator, and the 16 symbol tone patterns. Pure functions on samples (8000 Hz, i16)
//! so the modem core, the tests and the oracle tool share them. No audio device, no PTT.

// The relay binary reaches it through the modem core later; the tool and the tests use it now.
#![allow(dead_code)]

use std::f64::consts::PI;

pub const FS: f64 = 8000.0;
pub const NFFT: usize = 256;
pub const GUARD: usize = 64;
pub const SYM: usize = NFFT + GUARD;
pub const XFADE: usize = 32;
pub const TONES: usize = 32;
pub const HOP: usize = 13;
pub const PRE_SYMS: usize = 4;
pub const DATA_SYMS: usize = 320;
pub const FRAME_BYTES: usize = 100;
pub const N: usize = 1600;
pub const K: usize = 800;
pub const TXAMP: f64 = 2200.0;
const FC: f64 = 1500.0 - 0.5 * FS / NFFT as f64;
const PREAMBLE: [usize; 4] = [4, 20, 12, 28];
const POSTAMBLE: [usize; 4] = [12, 28, 20, 4];
pub const ACK_TONES: [usize; 8] = [8, 14, 10, 24, 26, 2, 18, 30];
pub const BREAK_TONES: [usize; 8] = [12, 28, 4, 6, 20, 16, 22, 30];
pub const HAIL_TONES: [usize; 8] = [0, 10, 2, 22, 6, 12, 14, 26];
/// Burst length in samples: preamble, data, postamble.
pub const BURST_SAMPLES: usize = (PRE_SYMS + DATA_SYMS + PRE_SYMS) * SYM;

/// One geometry of the burst (spec sections 3.1 and 3.6): the FFT size and carrier, and what the receiver searches. Frame, code,
/// interleaver, tones and patterns are the same in every one.
// [@ANCHOR: mercury_mfsk_geom]
#[derive(Debug, PartialEq)]
pub struct Geom {
    pub name: &'static str,
    pub nfft: usize,
    /// Carrier (Hz), half a bin below 1500 Hz.
    pub fc: f64,
    /// Dial offsets searched: steps of `hb_hz` either side.
    hb_range: i32,
    /// One step of the dial offset search (Hz): 15.625 in both, a half bin at the floor and a quarter bin at MFSK2K.
    hb_hz: f64,
    /// The receiver's band-pass (Hz).
    band: (f64, f64),
}

/// The floor: Nfft 256, 31.25 Hz tones from 1015.6 to 1984.4 Hz, 13.12 s.
pub const FLOOR: Geom = Geom {
    name: "MFSK",
    nfft: NFFT,
    fc: FC,
    hb_range: 7,
    hb_hz: 15.625,
    band: (900.0, 2100.0),
};

/// MFSK2K (Mercury's MFSK_W2, level 1): Nfft 128, 62.5 Hz tones from 531.25 to 2468.75 Hz, 6.56 s (spec section 3.6).
pub const W2: Geom = Geom {
    name: "MFSK2K",
    nfft: 128,
    fc: 1500.0 - 0.5 * FS / 128.0,
    hb_range: 6,
    hb_hz: 15.625,
    band: (400.0, 2600.0),
};

/// MFSK500 (Mercury's MFSK_N32, the 500 Hz floor): Nfft 512, 15.625 Hz tones from 1257.8 to 1742.2 Hz, 26.24 s (spec section 3.7).
pub const N500: Geom = Geom {
    name: "MFSK500",
    nfft: 512,
    fc: 1500.0 - 0.5 * FS / 512.0,
    hb_range: 12,
    hb_hz: 7.8125,
    band: (1100.0, 1900.0),
};

impl Geom {
    /// Which of the three geometries this is (0 the floor, 1 MFSK2K, 2 MFSK500), for the per-geometry tables.
    // [@ANCHOR: mercury_mfsk_geom_index]
    fn index(&self) -> usize {
        match self.nfft {
            128 => 1,
            512 => 2,
            _ => 0,
        }
    }

    /// The guard: a quarter of the FFT.
    // [@ANCHOR: mercury_mfsk_geom_guard]
    pub fn guard(&self) -> usize {
        self.nfft / 4
    }

    /// Samples in a symbol, guard included.
    // [@ANCHOR: mercury_mfsk_geom_sym]
    pub fn sym(&self) -> usize {
        self.nfft + self.guard()
    }

    /// Samples in a burst: preamble, data, postamble.
    // [@ANCHOR: mercury_mfsk_geom_burst_samples]
    pub fn burst_samples(&self) -> usize {
        (PRE_SYMS + DATA_SYMS + PRE_SYMS) * self.sym()
    }
}

/// CRC-16 of the frame check (spec section 5): CCITT polynomial 0x1021, initial 0xFFFF, no reflection.
// [@ANCHOR: mercury_mfsk_crc16]
pub fn crc16(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for &b in data {
        let mut x = ((crc >> 8) as u8) ^ b;
        x ^= x >> 4;
        crc = (crc << 8) ^ ((x as u16) << 12) ^ ((x as u16) << 5) ^ (x as u16);
    }
    crc
}

/// Builds the 100 byte modem frame: up to 98 payload bytes, zero padded, then the CRC (XORed with `seed`) big-endian.
// [@ANCHOR: mercury_mfsk_make_frame]
pub fn make_frame(payload: &[u8], seed: u16) -> [u8; FRAME_BYTES] {
    let mut f = [0u8; FRAME_BYTES];
    let n = payload.len().min(FRAME_BYTES - 2);
    f[..n].copy_from_slice(&payload[..n]);
    let c = crc16(&f[..FRAME_BYTES - 2]) ^ seed;
    f[FRAME_BYTES - 2] = (c >> 8) as u8;
    f[FRAME_BYTES - 1] = c as u8;
    f
}

/// True when the frame's check matches with `seed` (0 is the plain CRC).
// [@ANCHOR: mercury_mfsk_frame_ok]
pub fn frame_ok(f: &[u8], seed: u16) -> bool {
    f.len() == FRAME_BYTES
        && crc16(&f[..FRAME_BYTES - 2]) ^ seed
            == u16::from_be_bytes([f[FRAME_BYTES - 2], f[FRAME_BYTES - 1]])
}

/// The interleaver permutation (spec section 6): slot `t` carries coded bit `perm[t]`.
// [@ANCHOR: mercury_mfsk_interleaver]
pub fn interleaver(n: usize) -> Vec<usize> {
    let mut perm: Vec<usize> = (0..n).collect();
    let mut s: u64 = 0x9E37_79B9_7F4A_7C15;
    for i in (1..n).rev() {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        let j = (s % (i as u64 + 1)) as usize;
        perm.swap(i, j);
    }
    perm
}

/// The rate 1/2 LDPC code: each check's variable list (spec section 4), from the data file.
// [@ANCHOR: mercury_mfsk_ldpc_struct]
pub struct Ldpc {
    checks: Vec<Vec<usize>>,
}

impl Ldpc {
    // [@ANCHOR: mercury_mfsk_ldpc_new]
    pub fn new() -> Ldpc {
        let checks = include_str!("data/mercury_ldpc_8_16.txt")
            .lines()
            .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
            .map(|l| l.split_whitespace().map(|v| v.parse().unwrap()).collect())
            .collect();
        Ldpc { checks }
    }

    /// Systematic encode: 800 info bits to 1600 coded bits (parity accumulates down the checks).
    // [@ANCHOR: mercury_mfsk_ldpc_encode]
    pub fn encode(&self, info: &[u8]) -> Vec<u8> {
        let mut c = info.to_vec();
        c.resize(N, 0);
        let mut prev = 0u8;
        for (i, row) in self.checks.iter().enumerate() {
            let mut p = prev;
            for &v in row.iter().filter(|&&v| v < K) {
                p ^= c[v];
            }
            c[K + i] = p;
            prev = p;
        }
        c
    }

    /// Normalised min-sum decode (factor 0.75); positive LLR favours 0. Returns the info bits when every check holds.
    // [@ANCHOR: mercury_mfsk_ldpc_decode]
    pub fn decode(&self, llr: &[f32], max_iter: usize) -> Option<Vec<u8>> {
        let mut edges = Vec::new(); // (check, var)
        for (ci, row) in self.checks.iter().enumerate() {
            for &v in row {
                edges.push((ci, v));
            }
        }
        let mut vedges: Vec<Vec<usize>> = vec![Vec::new(); N];
        for (e, &(_, v)) in edges.iter().enumerate() {
            vedges[v].push(e);
        }
        let mut cstart = Vec::with_capacity(self.checks.len() + 1);
        let mut e = 0;
        for row in &self.checks {
            cstart.push(e);
            e += row.len();
        }
        cstart.push(e);
        let mut m_vc: Vec<f32> = edges.iter().map(|&(_, v)| llr[v]).collect();
        let mut m_cv = vec![0f32; edges.len()];
        let mut total = vec![0f32; N];
        for _ in 0..max_iter {
            for ci in 0..self.checks.len() {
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
            for v in 0..N {
                let sum: f32 = llr[v] + vedges[v].iter().map(|&e| m_cv[e]).sum::<f32>();
                total[v] = sum;
                for &e in &vedges[v] {
                    m_vc[e] = (sum - m_cv[e]).clamp(-1e3, 1e3);
                }
            }
            let ok = self
                .checks
                .iter()
                .all(|row| row.iter().fold(0u8, |p, &v| p ^ (total[v] < 0.0) as u8) == 0);
            if ok {
                return Some((0..K).map(|i| (total[i] < 0.0) as u8).collect());
            }
        }
        None
    }
}

impl Default for Ldpc {
    fn default() -> Self {
        Ldpc::new()
    }
}

// [@ANCHOR: mercury_mfsk_gray_to_binary]
fn gray_to_binary(v: usize) -> usize {
    let mut b = v;
    let mut s = v >> 1;
    while s != 0 {
        b ^= s;
        s >>= 1;
    }
    b
}

/// One tone of the burst: its tone number per symbol.
// [@ANCHOR: mercury_mfsk_data_tones]
fn data_tones(frame: &[u8]) -> Vec<usize> {
    let info: Vec<u8> = (0..K).map(|i| (frame[i / 8] >> (7 - i % 8)) & 1).collect();
    let coded = Ldpc::new().encode(&info);
    let perm = interleaver(N);
    let slots: Vec<u8> = perm.iter().map(|&j| coded[j]).collect();
    (0..DATA_SYMS)
        .map(|s| {
            let v = slots[s * 5..s * 5 + 5]
                .iter()
                .fold(0usize, |a, &b| a * 2 + b as usize);
            (gray_to_binary(v) + s * HOP) % TONES
        })
        .collect()
}

/// Streaming burst synthesiser: symbols are added one tone at a time; the cross-fade and the carrier phase continue across them.
// [@ANCHOR: mercury_mfsk_synth_struct]
struct Synth {
    g: &'static Geom,
    out: Vec<i16>,
    n: usize,
    tail: Option<Vec<(f64, f64)>>,
    rise: [f64; XFADE],
    carrier: Vec<(f64, f64)>,
}

impl Synth {
    // [@ANCHOR: mercury_mfsk_synth_new]
    fn new(g: &'static Geom) -> Synth {
        let mut rise = [0.0; XFADE];
        for (j, r) in rise.iter_mut().enumerate() {
            *r = 0.5 * (1.0 - (PI * (j as f64 + 0.5) / XFADE as f64).cos());
        }
        let carrier = (0..1024)
            .map(|n| {
                let ph = 2.0 * PI * g.fc / FS * n as f64;
                (ph.cos(), ph.sin())
            })
            .collect();
        Synth {
            g,
            out: Vec::new(),
            n: 0,
            tail: None,
            rise,
            carrier,
        }
    }

    /// One symbol of tone `t`. `last` fades the burst out over the symbol's end.
    // [@ANCHOR: mercury_mfsk_synth_symbol]
    fn symbol(&mut self, t: usize, last: bool) {
        let (nfft, guard, sym) = (self.g.nfft, self.g.guard(), self.g.sym());
        let f = t as f64 - 16.0;
        let amp = 50.0f64.sqrt();
        let body: Vec<(f64, f64)> = (0..nfft)
            .map(|n| {
                let ph = 2.0 * PI * f * n as f64 / nfft as f64;
                (amp * ph.cos(), amp * ph.sin())
            })
            .collect();
        let mut cp: Vec<(f64, f64)> = (0..sym).map(|j| body[(j + nfft - guard) % nfft]).collect();
        for j in 0..XFADE {
            cp[j].0 *= self.rise[j];
            cp[j].1 *= self.rise[j];
            if let Some(t) = &self.tail {
                cp[j].0 += t[j].0;
                cp[j].1 += t[j].1;
            }
        }
        if last {
            for j in 0..XFADE {
                let r = self.rise[XFADE - 1 - j];
                cp[sym - XFADE + j].0 *= r;
                cp[sym - XFADE + j].1 *= r;
            }
            self.tail = None;
        } else {
            self.tail = Some(
                (0..XFADE)
                    .map(|j| {
                        (
                            body[j].0 * self.rise[XFADE - 1 - j],
                            body[j].1 * self.rise[XFADE - 1 - j],
                        )
                    })
                    .collect(),
            );
        }
        for c in cp {
            let p = self.carrier[self.n & 1023];
            self.n += 1;
            let v = TXAMP * (c.0 * p.0 + c.1 * p.1);
            self.out
                .push(v.clamp(-32768.0, 32767.0).round_ties_even() as i16);
        }
    }
}

/// A whole burst for a 100 byte frame: preamble, 320 data symbols, postamble (spec section 3).
// [@ANCHOR: mercury_mfsk_modulate]
pub fn modulate(frame: &[u8; FRAME_BYTES]) -> Vec<i16> {
    modulate_in(&FLOOR, frame)
}

/// The burst of a frame in geometry `g`.
// [@ANCHOR: mercury_mfsk_modulate_in]
pub fn modulate_in(g: &'static Geom, frame: &[u8; FRAME_BYTES]) -> Vec<i16> {
    let mut s = Synth::new(g);
    for &t in &PREAMBLE {
        s.symbol(t, false);
    }
    for t in data_tones(frame) {
        s.symbol(t, false);
    }
    for (i, &t) in POSTAMBLE.iter().enumerate() {
        s.symbol(t, i == POSTAMBLE.len() - 1);
    }
    s.out
}

/// The tone of symbol `p` of a 16 symbol pattern from an 8 tone list (spec section 7).
pub fn pattern_tone(list: &[usize; 8], p: usize) -> usize {
    (list[p % 8] + p * HOP) % TONES
}

/// A 16 symbol ACK, BREAK or HAIL pattern burst.
// [@ANCHOR: mercury_mfsk_pattern]
pub fn pattern(list: &[usize; 8]) -> Vec<i16> {
    pattern_in(&FLOOR, list)
}

/// A pattern burst in geometry `g`: the session floor's, the 1 kHz floor or MFSK500 (spec section 7).
// [@ANCHOR: mercury_mfsk_pattern_in]
pub fn pattern_in(g: &'static Geom, list: &[usize; 8]) -> Vec<i16> {
    pattern_from_tones(
        g,
        &(0..16).map(|p| pattern_tone(list, p)).collect::<Vec<_>>(),
    )
}

/// A burst of one tone per symbol in geometry `g`, cross-faded and faded out at the end.
// [@ANCHOR: mercury_mfsk_pattern_from_tones]
pub fn pattern_from_tones(g: &'static Geom, tones: &[usize]) -> Vec<i16> {
    let mut s = Synth::new(g);
    for (i, &t) in tones.iter().enumerate() {
        s.symbol(t, i == tones.len() - 1);
    }
    s.out
}

/// Correlation of the window of geometry `g` at `q` with tone `t` (no dial offset).
// [@ANCHOR: mercury_mfsk_corr_at]
pub fn corr_at(g: &'static Geom, x: &[f64], q: usize, t: usize) -> (f64, f64) {
    corr(g, x, q, t, 0)
}

/// The tone band-pass of geometry `g` as a public entry for the pattern detector.
// [@ANCHOR: mercury_mfsk_bandpass_f64]
pub fn bandpass_f64(g: &'static Geom, x: &[i16]) -> Vec<f64> {
    bandpass(g, x)
}

/// Audio frequency of tone `t` in geometry `g`, shifted by `hb` steps of the dial search: the spectrum is mirrored, tone 0 is the highest.
// [@ANCHOR: mercury_mfsk_tone_hz]
fn tone_hz(g: &Geom, t: usize, hb: i32) -> f64 {
    let bin = FS / g.nfft as f64;
    g.fc + bin * (16.0 - t as f64) + g.hb_hz * hb as f64
}

/// One row per (tone, offset) of (cosine, sine) over the window.
// [@ANCHOR: mercury_mfsk_probe_table_type]
type ProbeTable = Vec<Vec<(f64, f64)>>;

/// Cosine and sine of every tone at every searched offset over one 256 sample window, built once.
// [@ANCHOR: mercury_mfsk_probe_table]
fn probe_table(g: &'static Geom) -> &'static ProbeTable {
    static T: [std::sync::OnceLock<ProbeTable>; 3] = [const { std::sync::OnceLock::new() }; 3];
    T[g.index()].get_or_init(|| {
        let mut v = Vec::new();
        for t in 0..TONES {
            for hb in -g.hb_range..=g.hb_range {
                let w = 2.0 * PI * tone_hz(g, t, hb) / FS;
                v.push(
                    (0..g.nfft)
                        .map(|i| (w * i as f64).sin_cos())
                        .map(|(s, c)| (c, s))
                        .collect(),
                );
            }
        }
        v
    })
}

/// Complex correlation of the 256 samples starting at `q` with tone `t` at `hb` half-bins offset.
// [@ANCHOR: mercury_mfsk_corr]
fn corr(g: &'static Geom, x: &[f64], q: usize, t: usize, hb: i32) -> (f64, f64) {
    let probe = &probe_table(g)[t * (2 * g.hb_range as usize + 1) + (hb + g.hb_range) as usize];
    let (mut re, mut im) = (0.0, 0.0);
    for (&v, &(c, s)) in x[q..q + g.nfft].iter().zip(probe) {
        re += v * c;
        im += v * s;
    }
    (re, im)
}

fn energy(g: &Geom, x: &[f64], q: usize) -> f64 {
    x[q..q + g.nfft].iter().map(|&v| v * v).sum()
}

/// Preamble or postamble match at sample `start` (the first symbol's start) and `hb`: mean over the symbols of the
/// share of the window's energy that sits at the expected tone, 1.0 for a clean burst.
// [@ANCHOR: mercury_mfsk_sync_metric]
fn sync_metric(g: &'static Geom, x: &[f64], start: usize, hb: i32, tones: &[usize]) -> f64 {
    let mut sum = 0.0;
    for (i, &t) in tones.iter().enumerate() {
        let q = start + i * g.sym() + g.guard();
        if q + g.nfft > x.len() {
            return 0.0;
        }
        let e = energy(g, x, q);
        if e <= 0.0 {
            return 0.0;
        }
        let (re, im) = corr(g, x, q, t, hb);
        sum += (re * re + im * im) / (e * g.nfft as f64 / 2.0);
    }
    sum / tones.len() as f64
}

/// Joint preamble and postamble match for a burst starting at `start`.
fn burst_metric(g: &'static Geom, x: &[f64], start: usize, hb: i32) -> f64 {
    let post = start + (PRE_SYMS + DATA_SYMS) * g.sym();
    0.5 * (sync_metric(g, x, start, hb, &PREAMBLE) + sync_metric(g, x, post, hb, &POSTAMBLE))
}

/// Candidate burst starts, best first: (start sample of the preamble, half-bin offset, metric). A burst's preamble and its
/// postamble are both known tone sequences a known distance apart, so they are scored together over +-7 half-bins.
// [@ANCHOR: mercury_mfsk_find_syncs]
fn find_syncs(g: &'static Geom, x: &[f64], min_metric: f64) -> Vec<(usize, i32, f64)> {
    let burst = g.burst_samples();
    // The metric is flat while the window lies in a symbol's clean part (guard minus cross-fade: 32 samples at the floor, none at
    // MFSK2K); the fine search centres on a span of that many start positions (step 2), at least one.
    let span = ((g.guard() - XFADE) / 2).max(1);
    if x.len() < burst {
        return Vec::new();
    }
    let mut coarse: Vec<(usize, i32, f64)> = Vec::new();
    let mut d = 0;
    while d + burst <= x.len() {
        let mut bm = (0.0, 0);
        for hb in -g.hb_range..=g.hb_range {
            let m = burst_metric(g, x, d, hb);
            if m > bm.0 {
                bm = (m, hb);
            }
        }
        coarse.push((d, bm.1, bm.0));
        d += 16;
    }
    // Local maxima of the coarse scan, strongest first.
    let mut peaks: Vec<(usize, i32, f64)> = (0..coarse.len())
        .filter(|&i| {
            let lo = i.saturating_sub(8);
            let hi = (i + 8).min(coarse.len() - 1);
            coarse[lo..=hi].iter().all(|c| c.2 <= coarse[i].2)
        })
        .map(|i| coarse[i])
        .collect();
    peaks.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap());
    peaks.truncate(6);
    // Around each: the metric is flat while the 256 sample window lies inside a symbol's clean part (a 32 sample range of start
    // positions), so take the centre of the best 32 sample span, at the best offset.
    let mut fine: Vec<(usize, i32, f64)> = Vec::new();
    for &(d, hb0, _) in &peaks {
        let lo = d.saturating_sub(48);
        let mut best_c = (0.0, 0usize, hb0);
        for hb in [hb0 - 1, hb0, hb0 + 1]
            .into_iter()
            .filter(|h| h.abs() <= g.hb_range)
        {
            let ms: Vec<(usize, f64)> = (lo..=d + 48)
                .step_by(2)
                .filter(|&p| p + burst <= x.len())
                .map(|p| (p, burst_metric(g, x, p, hb)))
                .collect();
            for w in ms.windows(span) {
                let avg = w.iter().map(|m| m.1).sum::<f64>() / span as f64;
                if avg > best_c.0 {
                    best_c = (avg, w[0].0 + span, hb);
                }
            }
        }
        if best_c.0 >= min_metric {
            fine.push((best_c.1, best_c.2, best_c.0));
        }
    }
    fine.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap());
    fine
}

/// How much of the data symbols' energy sits in one tone each (every 6th data symbol, 54 of the 320) for a burst starting at `start`:
/// near 1 when the windows are aligned and on frequency, near 1/32 on noise. Unlike the preamble this uses the data, which is most
/// of the burst, so it fixes the timing that the 8 sync symbols leave uncertain at low SNR.
// [@ANCHOR: mercury_mfsk_data_peakiness]
fn data_peakiness(g: &'static Geom, x: &[f64], start: usize, hb: i32) -> f64 {
    let first = start + PRE_SYMS * g.sym();
    let (mut top, mut all) = (0.0, 0.0);
    for s in (0..DATA_SYMS).step_by(DATA_SYMS / 48) {
        let q = first + s * g.sym() + g.guard();
        if q + g.nfft > x.len() {
            return 0.0;
        }
        let e: Vec<f64> = (0..TONES)
            .map(|t| {
                let (re, im) = corr(g, x, q, t, hb);
                re * re + im * im
            })
            .collect();
        top += e.iter().cloned().fold(0.0, f64::max);
        all += e.iter().sum::<f64>();
    }
    if all > 0.0 {
        top / all
    } else {
        0.0
    }
}

/// Improves a sync candidate with the data: tries start +-48 samples (step 4) and +-1 half-bin.
// [@ANCHOR: mercury_mfsk_refine]
fn refine(g: &'static Geom, x: &[f64], start: usize, hb: i32) -> (usize, i32) {
    let mut best = (data_peakiness(g, x, start, hb), start, hb);
    // step 4 at the floor; 1 at MFSK2K, whose cross-fade fills the guard
    let step = ((g.guard() - XFADE) / 8).max(1);
    for st in (start.saturating_sub(48)..=start + 48).step_by(step) {
        for h in [hb - 1, hb, hb + 1]
            .into_iter()
            .filter(|h| h.abs() <= g.hb_range)
        {
            let m = data_peakiness(g, x, st, h);
            if m > best.0 {
                best = (m, st, h);
            }
        }
    }
    (best.1, best.2)
}

/// Soft bits of the data symbols of a burst whose preamble starts at `start`; positive favours 0, clamped to +-5.
// [@ANCHOR: mercury_mfsk_data_llrs]
fn data_llrs(g: &'static Geom, x: &[f64], start: usize, hb: i32) -> Option<Vec<f32>> {
    let first = start + PRE_SYMS * g.sym();
    if first + DATA_SYMS * g.sym() > x.len() {
        return None;
    }
    let mut slots = vec![0f32; DATA_SYMS * 5];
    for s in 0..DATA_SYMS {
        let q = first + s * g.sym() + g.guard();
        let mut e = [0f64; TONES];
        for (m, em) in e.iter_mut().enumerate() {
            // m is the unhopped tone index; the tone on the air is (m + 13 s) mod 32.
            let (re, im) = corr(g, x, q, (m + s * HOP) % TONES, hb);
            *em = re * re + im * im;
        }
        let mx = e.iter().cloned().fold(0.0, f64::max);
        let rest: f64 = (e.iter().sum::<f64>() - mx) / (TONES - 1) as f64;
        let noise = rest.max(1e-30);
        for k in 0..5 {
            let mask = 16 >> k;
            let (mut e0, mut e1) = (-1e30f64, -1e30f64);
            for (m, &em) in e.iter().enumerate() {
                if (m ^ (m >> 1)) & mask != 0 {
                    e1 = e1.max(em);
                } else {
                    e0 = e0.max(em);
                }
            }
            slots[s * 5 + k] = ((e0 - e1) / (2.0 * noise)).clamp(-5.0, 5.0) as f32;
        }
    }
    Some(slots)
}

/// Band-pass of the 32 tones (about 900 to 2100 Hz): a 127 tap windowed-sinc FIR, so the sync statistic and the noise estimate see
/// the noise of the tone band only, not of the whole 4 kHz.
// [@ANCHOR: mercury_mfsk_bandpass]
fn bandpass(g: &'static Geom, x: &[i16]) -> Vec<f64> {
    let h = bandpass_taps(g);
    let half = h.len() / 2;
    (0..x.len())
        .map(|i| {
            let mut a = 0.0;
            for (k, &c) in h.iter().enumerate() {
                if let Some(&v) = (i + half).checked_sub(k).and_then(|j| x.get(j)) {
                    a += c * v as f64;
                }
            }
            a
        })
        .collect()
}

/// The band-pass taps of a geometry (built once each).
// [@ANCHOR: mercury_mfsk_bandpass_taps]
fn bandpass_taps(g: &'static Geom) -> &'static Vec<f64> {
    static T: [std::sync::OnceLock<Vec<f64>>; 3] = [const { std::sync::OnceLock::new() }; 3];
    T[g.index()].get_or_init(|| {
        const TAPS: usize = 127;
        let (lo, hi) = (g.band.0 / FS, g.band.1 / FS);
        (0..TAPS)
            .map(|i| {
                let n = i as f64 - (TAPS / 2) as f64;
                let sinc = |f: f64| {
                    if n == 0.0 {
                        2.0 * f
                    } else {
                        (2.0 * PI * f * n).sin() / (PI * n)
                    }
                };
                let w = 0.54 - 0.46 * (2.0 * PI * i as f64 / (TAPS - 1) as f64).cos();
                (sinc(hi) - sinc(lo)) * w
            })
            .collect()
    })
}

/// SNR in 3 kHz (dB) of a decoded burst from its known tones: for each data symbol the energy of its tone (at a dial offset searched
/// to 0.5 Hz and a timing searched to 1 sample around the receiver's) against the rest of the window's energy, which is the noise the
/// band-pass let through; that noise is referred from the band-pass's equivalent bandwidth to 3 kHz. The tone's own share of noise
/// (one bin of it) is taken out. Clamped to -30 .. +60 dB.
// [@ANCHOR: mercury_mfsk_snr3k]
fn snr3k(g: &'static Geom, x: &[f64], start: usize, hb: i32, frame: &[u8; FRAME_BYTES]) -> f32 {
    let tones = data_tones(frame);
    let first = start + PRE_SYMS * g.sym() + g.guard();
    // (sum of 2|C|^2 / N, sum of window energy) for a timing shift and an offset from the dial search grid's
    let sums = |dt: i64, df: f64| -> Option<(f64, f64)> {
        let (mut s, mut t) = (0.0, 0.0);
        for (k, &tone) in tones.iter().enumerate() {
            let q = (first + k * g.sym()) as i64 + dt;
            if q < 0 || q as usize + g.nfft > x.len() {
                return None;
            }
            let w = 2.0 * PI * (tone_hz(g, tone, hb) + df) / FS;
            let (mut re, mut im, mut e) = (0.0, 0.0, 0.0);
            for (n, &v) in x[q as usize..q as usize + g.nfft].iter().enumerate() {
                let (sn, cs) = (w * n as f64).sin_cos();
                re += v * cs;
                im += v * sn;
                e += v * v;
            }
            s += 2.0 * (re * re + im * im) / g.nfft as f64;
            t += e;
        }
        Some((s, t))
    };
    let score = |dt, df| sums(dt, df).map_or(0.0, |(s, _)| s);
    let best_df = |dt: i64| {
        (-16..=16)
            .map(|i| i as f64 * 0.5)
            .max_by(|&a, &b| score(dt, a).total_cmp(&score(dt, b)))
            .unwrap_or(0.0)
    };
    let df = best_df(0);
    let dt = (-12..=12)
        .max_by(|&a, &b| score(a, df).total_cmp(&score(b, df)))
        .unwrap_or(0);
    let df = best_df(dt);
    let Some((s, t)) = sums(dt, df) else {
        return f32::NAN;
    };
    // equivalent (one-sided) noise bandwidth of the band-pass, and the share of the window's noise one bin holds
    let b = bandpass_taps(g).iter().map(|h| h * h).sum::<f64>() * FS / 2.0;
    let k = FS / g.nfft as f64 / b;
    let sig = ((s - t * k) / (1.0 - k)).max(0.0);
    let noise = (t - sig).max(t * 1e-9);
    (10.0 * (sig / noise * b / 3000.0).max(1e-3).log10()).clamp(-30.0, 60.0) as f32
}

/// What a decode returns.
// [@ANCHOR: mercury_mfsk_decoded_struct]
#[derive(Debug, Clone, PartialEq)]
pub struct Decoded {
    pub frame: [u8; FRAME_BYTES],
    /// Start sample of the burst (its preamble), dial offset found in 15.625 Hz steps (half bins at the floor), and the sync metric.
    pub start: usize,
    pub half_bins: i32,
    pub metric: f64,
    /// Estimated SNR in 3 kHz, dB (`snr3k`), what a poll's SNR code carries.
    pub snr_db: f32,
}

/// Zero samples `demodulate` puts before and after the input: more than the largest guard (MFSK500's 128), so the timing search
/// finds the whole flat span of a burst flush with the buffer's start.
const EDGE_PAD: usize = 192;

/// Finds a burst in `x` and decodes it; the frame's check must hold with `seed` (or plain when `accept_plain`).
// [@ANCHOR: mercury_mfsk_demodulate]
pub fn demodulate(samples: &[i16], seed: u16, accept_plain: bool) -> Option<Decoded> {
    demodulate_in(&FLOOR, samples, seed, accept_plain)
}

/// `demodulate` for a burst in geometry `g`.
// [@ANCHOR: mercury_mfsk_demodulate_in]
pub fn demodulate_in(
    g: &'static Geom,
    samples: &[i16],
    seed: u16,
    accept_plain: bool,
) -> Option<Decoded> {
    // Silence on both sides, so a burst flush with the buffer's start or end still has the whole range of start positions the
    // timing search needs (it scans +-48 samples around a coarse peak and centres on a 32 sample span).
    let mut x = vec![0.0; EDGE_PAD];
    x.extend(bandpass(g, samples));
    x.resize(x.len() + EDGE_PAD, 0.0);
    let x = &x;
    let ldpc = Ldpc::new();
    let perm = interleaver(N);
    for (pos, hb, metric) in find_syncs(g, x, 0.05).into_iter().take(6) {
        let (start, hb) = refine(g, x, pos, hb);
        {
            let Some(slots) = data_llrs(g, x, start, hb) else {
                continue;
            };
            let mut llr = vec![0f32; N];
            for (t, &l) in slots.iter().enumerate() {
                llr[perm[t]] = l;
            }
            if let Some(info) = ldpc.decode(&llr, 50) {
                let mut frame = [0u8; FRAME_BYTES];
                for (i, b) in info.iter().enumerate() {
                    frame[i / 8] |= b << (7 - i % 8);
                }
                if frame_ok(&frame, seed) || (accept_plain && frame_ok(&frame, 0)) {
                    return Some(Decoded {
                        frame,
                        start: start.saturating_sub(EDGE_PAD),
                        half_bins: hb,
                        metric,
                        snr_db: snr3k(g, x, start, hb, &frame),
                    });
                }
            }
        }
    }
    None
}

#[cfg(test)]
#[path = "mfsk_tests.rs"]
mod tests;
