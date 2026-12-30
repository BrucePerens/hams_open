// SPDX-License-Identifier: AGPL-3.0-or-later

//! The C4FM modem of Project 25 Phase 1 at the baseband level: 4800 symbols per second, deviation +1800, +600,
//! -600, -1800 Hz for the dibits 01, 00, 10, 11. The transmit filter is a raised cosine (roll-off 0.2, flat to
//! 1920 Hz, zero from 2880 Hz) with the inverse of a one-symbol integrator; the receiver is that integrator, so the
//! two together have no intersymbol interference (TIA-102.BAAA's filters, computed here from their definitions).
//! The modulator's output is the wanted frequency deviation in hertz; the demodulator takes an FM discriminator's
//! output (any linear scale, any constant offset). Tested against itself and MMDVM's P25 modem, never against a
//! radio; this module keys no transmitter.

use std::f32::consts::PI;
use std::sync::OnceLock;

use crate::dmr_demod::dmr_dibit_level;
use crate::p25_frame::{p25_read_nid, P25_SYNC};

const SYMBOL_RATE: f32 = 4800.0;
/// Hertz of deviation per symbol level: the outer levels (3) are 1800 Hz.
const HZ_PER_LEVEL: f32 = 600.0;
/// Symbols of pulse kept on each side of its centre.
const SPAN: f32 = 8.0;
/// Pulse table points per symbol.
const FINE: usize = 64;
const SYNC_SYMBOLS: usize = 24;
/// Symbols from the sync's first to the end of the network identifier.
const NID_SYMBOLS: usize = 57;
/// Least correlation with the sync pattern that counts as a sync.
const SYNC_THRESHOLD: f32 = 0.9;

/// One data unit found in the signal.
#[derive(Debug, Clone, PartialEq)]
// [@ANCHOR: ham_digital_modes:P25DemodFrame]
pub struct P25DemodFrame {
    /// Sample index (rounded) of the centre of the first symbol.
    pub start: usize,
    /// Correlation with the sync pattern, 0 to 1.
    pub quality: f32,
    /// The unit as received, sync included, ready for `p25_parse`.
    pub bytes: Vec<u8>,
}

/// The transmit pulse for t >= 0 symbols, tabulated: the inverse Fourier transform of the raised cosine times
/// x / sin x (x = pi f / symbol rate).
// [@ANCHOR: ham_digital_modes:p25_pulse_table]
fn pulse_table() -> &'static [f32] {
    static TABLE: OnceLock<Vec<f32>> = OnceLock::new();
    TABLE.get_or_init(|| {
        const STEPS: usize = 480;
        // Frequencies in units of the symbol rate, midpoint rule over 0 to 0.6.
        let spectrum: Vec<(f32, f32)> = (0..STEPS)
            .map(|i| {
                let v = (i as f32 + 0.5) * 0.6 / STEPS as f32;
                let rc = if v < 0.4 {
                    1.0
                } else {
                    0.5 + 0.5 * (PI * (v - 0.4) / 0.2).cos()
                };
                (v, rc * PI * v / (PI * v).sin())
            })
            .collect();
        (0..=SPAN as usize * FINE)
            .map(|i| {
                let t = i as f32 / FINE as f32;
                let sum: f32 = spectrum
                    .iter()
                    .map(|&(v, h)| h * (2.0 * PI * v * t).cos())
                    .sum();
                2.0 * sum * 0.6 / STEPS as f32
            })
            .collect()
    })
}

// [@ANCHOR: ham_digital_modes:p25_pulse]
fn pulse(t: f32) -> f32 {
    let table = pulse_table();
    let x = t.abs() * FINE as f32;
    let i = x as usize;
    if i + 1 >= table.len() {
        return 0.0;
    }
    table[i] + (table[i + 1] - table[i]) * (x - i as f32)
}

// [@ANCHOR: ham_digital_modes:p25_level]
fn level(bytes: &[u8], symbol: usize) -> f32 {
    dmr_dibit_level(bytes[symbol / 4] >> (6 - 2 * (symbol % 4)))
}

/// The baseband for `units` sent back to back, at `sample_rate` Hz (at least 2 samples per symbol; empty below
/// that), in hertz of deviation. Symbol `k` is centred at sample `(k + 8) * sample_rate / 4800`.
// [@ANCHOR: ham_digital_modes:p25_c4fm_modulate]
pub fn p25_c4fm_modulate(units: &[&[u8]], sample_rate: f32) -> Vec<f32> {
    let sps = sample_rate / SYMBOL_RATE;
    let symbols: usize = units.iter().map(|u| u.len() * 4).sum();
    if sps < 2.0 || symbols == 0 {
        return Vec::new();
    }
    let mut out = vec![0.0; ((symbols as f32 + 2.0 * SPAN) * sps).ceil() as usize];
    let values = units
        .iter()
        .flat_map(|u| (0..u.len() * 4).map(|k| level(u, k) * HZ_PER_LEVEL));
    for (k, value) in values.enumerate() {
        let centre = (k as f32 + SPAN) * sps;
        let from = ((centre - SPAN * sps).ceil().max(0.0)) as usize;
        let to = ((centre + SPAN * sps) as usize).min(out.len() - 1);
        for (n, v) in out.iter_mut().enumerate().take(to + 1).skip(from) {
            *v += value * pulse((n as f32 - centre) / sps);
        }
    }
    out
}

/// The receive filter: the mean over one symbol time centred on each sample (end samples held).
// [@ANCHOR: ham_digital_modes:p25_integrate]
pub(crate) fn integrate(samples: &[f32], sps: f32) -> Vec<f32> {
    let half = (sps / 2.0 + 0.5).floor() as isize;
    // Each sample stands for the interval half a sample either side of it; weigh it by its overlap.
    let taps: Vec<f32> = (-half..=half)
        .map(|n| ((sps / 2.0 + 0.5) - n.abs() as f32).clamp(0.0, 1.0))
        .collect();
    let sum: f32 = taps.iter().sum();
    let last = samples.len() as isize - 1;
    (0..=last)
        .map(|i| {
            taps.iter()
                .enumerate()
                .map(|(j, t)| t * samples[(i + j as isize - half).clamp(0, last) as usize])
                .sum::<f32>()
                / sum
        })
        .collect()
}

/// The sample at fractional position `pos` (inside the signal), by linear interpolation.
// [@ANCHOR: ham_digital_modes:p25_at]
fn at(samples: &[f32], pos: f32) -> f32 {
    let i = (pos as usize).min(samples.len() - 1);
    let next = samples[(i + 1).min(samples.len() - 1)];
    samples[i] + (next - samples[i]) * (pos - i as f32)
}

/// Least squares fit `x = a * level + c` over the sync symbols (their levels in `sync`) starting at `pos`:
/// (correlation, a, c). Shared with the NXDN modem.
// [@ANCHOR: ham_digital_modes:p25_fit]
pub(crate) fn fit(x: &[f32], pos: f32, sps: f32, sync: &[f32]) -> Option<(f32, f32, f32)> {
    if pos < 0.0 || pos + (sync.len() - 1) as f32 * sps > (x.len() - 1) as f32 {
        return None;
    }
    let n = sync.len() as f32;
    let (mut st, mut sv, mut stt, mut svv, mut stv) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for (k, &t) in sync.iter().enumerate() {
        let v = at(x, pos + k as f32 * sps);
        st += t;
        sv += v;
        stt += t * t;
        svv += v * v;
        stv += t * v;
    }
    let (vt, vv, cov) = (stt - st * st / n, svv - sv * sv / n, stv - st * sv / n);
    if vv <= 1e-9 {
        return None;
    }
    let a = cov / vt;
    Some((cov / (vt * vv).sqrt(), a, (sv - a * st) / n))
}

/// Hard decisions for `symbols` symbols from `pos`, or none if they run off the end.
// [@ANCHOR: ham_digital_modes:p25_slice]
pub(crate) fn slice(
    x: &[f32],
    pos: f32,
    sps: f32,
    a: f32,
    c: f32,
    symbols: usize,
) -> Option<Vec<u8>> {
    if pos + (symbols - 1) as f32 * sps > (x.len() - 1) as f32 {
        return None;
    }
    let mut bytes = vec![0u8; symbols / 4 + usize::from(!symbols.is_multiple_of(4))];
    for k in 0..symbols {
        let v = (at(x, pos + k as f32 * sps) - c) / a;
        let dibit: u8 = if v > 2.0 {
            0b01
        } else if v > 0.0 {
            0b00
        } else if v > -2.0 {
            0b10
        } else {
            0b11
        };
        bytes[k / 4] |= dibit << (6 - 2 * (k % 4));
    }
    Some(bytes)
}

/// Find the data units in `samples` (discriminator output at `sample_rate` Hz, at least 2 samples per symbol):
/// integrator, sync search by correlation, symbol timing from the correlation peak, level and offset fitted on the
/// sync, the network identifier for the unit's length, then hard slicing. A unit must lie wholly inside `samples`
/// and have a correctable identifier. An inverted signal is not found.
// [@ANCHOR: ham_digital_modes:p25_c4fm_demodulate]
pub fn p25_c4fm_demodulate(samples: &[f32], sample_rate: f32) -> Vec<P25DemodFrame> {
    let sps = sample_rate / SYMBOL_RATE;
    let mut out = Vec::new();
    if sps < 2.0 || samples.is_empty() {
        return out;
    }
    let x = integrate(samples, sps);
    let sync: [f32; SYNC_SYMBOLS] = std::array::from_fn(|k| level(&P25_SYNC, k));
    let score = |i: usize| fit(&x, i as f32, sps, &sync).map_or(0.0, |f| f.0);
    let mut i = 0;
    while i < x.len() {
        if score(i) < SYNC_THRESHOLD {
            i += 1;
            continue;
        }
        // The peak within the next symbol, then a parabola through it and its neighbours.
        let best = (i..i + sps.ceil() as usize)
            .max_by(|&a, &b| score(a).total_cmp(&score(b)))
            .unwrap_or(i);
        let (l, m, r) = (score(best.saturating_sub(1)), score(best), score(best + 1));
        let denom = l - 2.0 * m + r;
        let frac = if denom < -1e-6 {
            (0.5 * (l - r) / denom).clamp(-0.5, 0.5)
        } else {
            0.0
        };
        let p = (best as f32 + frac).max(0.0);
        let unit = fit(&x, p, sps, &sync).and_then(|(quality, a, c)| {
            let head = slice(&x, p, sps, a, c, NID_SYMBOLS)?;
            let (_, duid) = p25_read_nid(&head)?;
            Some((quality, slice(&x, p, sps, a, c, duid.frame_len() * 4)?))
        });
        match unit {
            Some((quality, bytes)) => {
                // Skip to just before the next unit could start.
                i = best + ((bytes.len() * 4 - 2) as f32 * sps) as usize;
                out.push(P25DemodFrame {
                    start: p.round() as usize,
                    quality,
                    bytes,
                });
            }
            None => i = best + 1,
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::p25_frame::{p25_ldu1_frame, p25_terminator_frame};

    fn units() -> [Vec<u8>; 3] {
        let voice = std::array::from_fn(|f| std::array::from_fn(|i| (f * 31 + i * 7) as u8));
        let ldu = p25_ldu1_frame(0x293, &[0; 9], &voice, [1, 2]).to_vec();
        [ldu.clone(), ldu, p25_terminator_frame(0x293).to_vec()]
    }

    /// Uniform deterministic noise, `peak` either side, after gain and offset.
    fn disturb(signal: &mut [f32], gain: f32, offset: f32, peak: f32) {
        let mut seed = 12345u32;
        for v in signal {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let r = (seed >> 8) as f32 / (1u32 << 23) as f32 - 1.0;
            *v = *v * gain + offset + r * peak;
        }
    }

    // Tests [@ANCHOR: ham_digital_modes:p25_c4fm_modulate]
    // Tests [@ANCHOR: ham_digital_modes:p25_pulse]
    // Tests [@ANCHOR: ham_digital_modes:p25_pulse_table]
    // Tests [@ANCHOR: ham_digital_modes:p25_integrate]
    #[test]
    fn transmit_and_receive_filters_have_no_intersymbol_interference() {
        let unit = units()[0].clone();
        assert!(p25_c4fm_modulate(&[&unit], 9000.0).is_empty());
        assert!(p25_c4fm_modulate(&[], 48000.0).is_empty());
        let sent = p25_c4fm_modulate(&[&unit], 48000.0);
        assert_eq!(sent.len(), (unit.len() * 4 + 16) * 10);
        let received = integrate(&sent, 10.0);
        for k in 0..unit.len() * 4 {
            let v = received[(k + 8) * 10] / HZ_PER_LEVEL;
            assert!((v - level(&unit, k)).abs() < 0.1, "symbol {k}: {v}");
        }
        let peak = sent.iter().fold(0f32, |m, v| m.max(v.abs()));
        assert!(peak > 1800.0 && peak < 4500.0, "{peak}");
    }

    // Tests [@ANCHOR: ham_digital_modes:p25_c4fm_demodulate]
    // Tests [@ANCHOR: ham_digital_modes:P25DemodFrame]
    // Tests [@ANCHOR: ham_digital_modes:p25_fit]
    // Tests [@ANCHOR: ham_digital_modes:p25_at]
    // Tests [@ANCHOR: ham_digital_modes:p25_slice]
    // Tests [@ANCHOR: ham_digital_modes:p25_level]
    #[test]
    fn units_come_back_bit_exact_through_gain_offset_and_noise_at_several_rates() {
        let units = units();
        let slices: Vec<&[u8]> = units.iter().map(Vec::as_slice).collect();
        for sample_rate in [24000.0f32, 48000.0, 50000.0] {
            let mut signal = vec![0.0; 137];
            signal.extend(p25_c4fm_modulate(&slices, sample_rate));
            signal.extend(vec![0.0; 200]);
            disturb(&mut signal, 0.001, 0.4, 0.3);
            let got = p25_c4fm_demodulate(&signal, sample_rate);
            assert_eq!(got.len(), 3, "rate {sample_rate}");
            for (g, sent) in got.iter().zip(&units) {
                assert_eq!(&g.bytes, sent, "rate {sample_rate}");
                assert!(g.quality > 0.95);
            }
            let first = 137.0 + SPAN * sample_rate / SYMBOL_RATE;
            assert!((got[0].start as f32 - first).abs() <= 1.5);
        }
    }

    #[test]
    fn silence_noise_an_inverted_and_a_cut_off_signal_give_nothing() {
        assert!(p25_c4fm_demodulate(&[], 48000.0).is_empty());
        assert!(p25_c4fm_demodulate(&vec![0.0; 6000], 48000.0).is_empty());
        let mut noise = vec![0.0; 20000];
        disturb(&mut noise, 1.0, 0.0, 1800.0);
        assert!(p25_c4fm_demodulate(&noise, 48000.0).is_empty());
        let unit = units()[0].clone();
        let mut signal = p25_c4fm_modulate(&[&unit], 48000.0);
        assert!(p25_c4fm_demodulate(&signal[..signal.len() - 500], 48000.0).is_empty());
        disturb(&mut signal, -1.0, 0.0, 0.0);
        assert!(p25_c4fm_demodulate(&signal, 48000.0).is_empty());
    }
}
