// SPDX-License-Identifier: AGPL-3.0-or-later

//! The four-level FSK modem of NXDN at 4800 bit/s (2400 symbols per second) at the baseband level: deviation +1050,
//! +350, -350, -1050 Hz for the dibits 01, 00, 10, 11. The transmit filter is a root raised cosine (roll-off 0.2)
//! times sinc, the receive filter the same root raised cosine divided by sinc, so the two together have no
//! intersymbol interference (computed here from those definitions). The modulator's output is the wanted frequency
//! deviation in hertz; the demodulator takes an FM discriminator's output (any linear scale, any constant offset).
//! Tested against itself and MMDVM's NXDN modem, never against a radio; this module keys no transmitter.

use std::f32::consts::PI;
use std::sync::OnceLock;

use crate::dmr_demod::dmr_dibit_level;
use crate::nxdn_frame::{nxdn_read_lich, NXDN_FRAME_LEN, NXDN_FSW};
use crate::p25_c4fm::{fit, slice};

const SYMBOL_RATE: f32 = 2400.0;
/// Hertz of deviation per symbol level: the outer levels (3) are 1050 Hz.
const HZ_PER_LEVEL: f32 = 350.0;
/// Symbols of pulse kept on each side of its centre.
const SPAN: f32 = 8.0;
/// Pulse table points per symbol.
const FINE: usize = 64;
const SYNC_SYMBOLS: usize = 10;
const FRAME_SYMBOLS: usize = NXDN_FRAME_LEN * 4;
/// Least correlation with the sync pattern that counts as a sync.
const SYNC_THRESHOLD: f32 = 0.9;

/// One frame found in the signal.
#[derive(Debug, Clone, PartialEq)]
// [@ANCHOR: ham_digital_modes:NxdnDemodFrame]
pub struct NxdnDemodFrame {
    /// Sample index (rounded) of the centre of the first symbol.
    pub start: usize,
    /// Correlation with the sync pattern, 0 to 1.
    pub quality: f32,
    /// The frame as received, sync included, ready for `nxdn_parse`.
    pub bytes: [u8; NXDN_FRAME_LEN],
}

/// The pulse for t >= 0 symbols of the filter sqrt(raised cosine) * (x / sin x)^`power`, x = pi f / symbol rate.
// [@ANCHOR: ham_digital_modes:nxdn_pulse_table]
fn pulse_table(power: i32) -> Vec<f32> {
    const STEPS: usize = 480;
    // Frequencies in units of the symbol rate, midpoint rule over 0 to 0.6.
    let spectrum: Vec<(f32, f32)> = (0..STEPS)
        .map(|i| {
            let v = (i as f32 + 0.5) * 0.6 / STEPS as f32;
            let root_rc = if v < 0.4 {
                1.0
            } else {
                (PI * (v - 0.4) / 0.4).cos()
            };
            (v, root_rc * (PI * v / (PI * v).sin()).powi(power))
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
}

/// The transmit (`transmit` true) or receive pulse at `t` symbol times from its centre.
// [@ANCHOR: ham_digital_modes:nxdn_pulse]
fn pulse(transmit: bool, t: f32) -> f32 {
    static TABLES: OnceLock<[Vec<f32>; 2]> = OnceLock::new();
    let tables = TABLES.get_or_init(|| [pulse_table(-1), pulse_table(1)]);
    let table = &tables[usize::from(!transmit)];
    let x = t.abs() * FINE as f32;
    let i = x as usize;
    if i + 1 >= table.len() {
        return 0.0;
    }
    table[i] + (table[i + 1] - table[i]) * (x - i as f32)
}

// [@ANCHOR: ham_digital_modes:nxdn_level]
fn level(bytes: &[u8], symbol: usize) -> f32 {
    dmr_dibit_level(bytes[symbol / 4] >> (6 - 2 * (symbol % 4)))
}

/// The baseband for `frames` sent back to back, at `sample_rate` Hz (at least 2 samples per symbol; empty below
/// that), in hertz of deviation. Symbol `k` is centred at sample `(k + 8) * sample_rate / 2400`.
// [@ANCHOR: ham_digital_modes:nxdn_c4fm_modulate]
pub fn nxdn_c4fm_modulate(frames: &[[u8; NXDN_FRAME_LEN]], sample_rate: f32) -> Vec<f32> {
    let sps = sample_rate / SYMBOL_RATE;
    if sps < 2.0 || frames.is_empty() {
        return Vec::new();
    }
    let symbols = frames.len() * FRAME_SYMBOLS;
    let mut out = vec![0.0; ((symbols as f32 + 2.0 * SPAN) * sps).ceil() as usize];
    for k in 0..symbols {
        let value = level(&frames[k / FRAME_SYMBOLS], k % FRAME_SYMBOLS) * HZ_PER_LEVEL;
        let centre = (k as f32 + SPAN) * sps;
        let from = ((centre - SPAN * sps).ceil().max(0.0)) as usize;
        let to = ((centre + SPAN * sps) as usize).min(out.len() - 1);
        for (n, v) in out.iter_mut().enumerate().take(to + 1).skip(from) {
            *v += value * pulse(true, (n as f32 - centre) / sps);
        }
    }
    out
}

/// The receive filter, unit gain at zero frequency, edges held at the end samples.
// [@ANCHOR: ham_digital_modes:nxdn_matched_filter]
fn matched_filter(samples: &[f32], sps: f32) -> Vec<f32> {
    let half = (SPAN * sps) as isize;
    let taps: Vec<f32> = (-half..=half)
        .map(|n| pulse(false, n as f32 / sps))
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

/// Find the frames in `samples` (discriminator output at `sample_rate` Hz, at least 2 samples per symbol): matched
/// filter, sync search by correlation, symbol timing from the correlation peak, level and offset fitted on the
/// sync, then hard slicing. The sync is only ten symbols long, so a frame also needs a link information channel
/// that passes its parity. Only frames that lie wholly inside `samples` are returned; an inverted signal is not
/// found.
// [@ANCHOR: ham_digital_modes:nxdn_c4fm_demodulate]
pub fn nxdn_c4fm_demodulate(samples: &[f32], sample_rate: f32) -> Vec<NxdnDemodFrame> {
    let sps = sample_rate / SYMBOL_RATE;
    let mut out = Vec::new();
    if sps < 2.0 || samples.is_empty() {
        return out;
    }
    let x = matched_filter(samples, sps);
    let sync: [f32; SYNC_SYMBOLS] = std::array::from_fn(|k| level(&NXDN_FSW, k));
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
        let frame = fit(&x, p, sps, &sync).and_then(|(quality, a, c)| {
            let bytes: [u8; NXDN_FRAME_LEN] =
                slice(&x, p, sps, a, c, FRAME_SYMBOLS)?.try_into().ok()?;
            nxdn_read_lich(&bytes)?;
            Some((quality, bytes))
        });
        match frame {
            Some((quality, bytes)) => {
                out.push(NxdnDemodFrame {
                    start: p.round() as usize,
                    quality,
                    bytes,
                });
                // Skip to just before the next frame could start.
                i = best + ((FRAME_SYMBOLS - 2) as f32 * sps) as usize;
            }
            None => i = best + 1,
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nxdn_frame::{nxdn_frame, NxdnBody, NxdnHalf, NxdnLich};

    fn frames() -> [[u8; NXDN_FRAME_LEN]; 3] {
        let lich = NxdnLich {
            channel_type: 2,
            functional: 0,
            option: 3,
            outbound: false,
        };
        std::array::from_fn(|k| {
            let half = NxdnHalf::Voice(std::array::from_fn(|i| (i * 37 + k * 11) as u8));
            let body = NxdnBody::Traffic {
                sacch: None,
                halves: [half, half],
            };
            nxdn_frame(lich, &body)
        })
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

    // Tests [@ANCHOR: ham_digital_modes:nxdn_c4fm_modulate]
    // Tests [@ANCHOR: ham_digital_modes:nxdn_pulse]
    // Tests [@ANCHOR: ham_digital_modes:nxdn_pulse_table]
    // Tests [@ANCHOR: ham_digital_modes:nxdn_matched_filter]
    #[test]
    fn transmit_and_receive_filters_have_no_intersymbol_interference() {
        let frame = frames()[0];
        assert!(nxdn_c4fm_modulate(&[frame], 4000.0).is_empty());
        assert!(nxdn_c4fm_modulate(&[], 48000.0).is_empty());
        let sent = nxdn_c4fm_modulate(&[frame], 48000.0);
        assert_eq!(sent.len(), (FRAME_SYMBOLS + 16) * 20);
        let received = matched_filter(&sent, 20.0);
        let gain = received[160] / (level(&frame, 0) * HZ_PER_LEVEL);
        for k in 0..FRAME_SYMBOLS {
            let v = received[(k + 8) * 20] / gain / HZ_PER_LEVEL;
            assert!((v - level(&frame, k)).abs() < 0.1, "symbol {k}: {v}");
        }
        let peak = sent.iter().fold(0f32, |m, v| m.max(v.abs()));
        assert!(peak > 700.0 && peak < 2500.0, "{peak}");
    }

    // Tests [@ANCHOR: ham_digital_modes:nxdn_c4fm_demodulate]
    // Tests [@ANCHOR: ham_digital_modes:NxdnDemodFrame]
    // Tests [@ANCHOR: ham_digital_modes:nxdn_level]
    #[test]
    fn frames_come_back_bit_exact_through_gain_offset_and_noise_at_several_rates() {
        let frames = frames();
        for sample_rate in [24000.0f32, 48000.0, 50000.0] {
            let mut signal = vec![0.0; 137];
            signal.extend(nxdn_c4fm_modulate(&frames, sample_rate));
            signal.extend(vec![0.0; 400]);
            disturb(&mut signal, 0.001, 0.4, 0.1);
            let got = nxdn_c4fm_demodulate(&signal, sample_rate);
            let bytes: Vec<_> = got.iter().map(|g| g.bytes).collect();
            assert_eq!(bytes, frames, "rate {sample_rate}");
            let first = 137.0 + SPAN * sample_rate / SYMBOL_RATE;
            assert!((got[0].start as f32 - first).abs() <= 2.0);
        }
    }

    #[test]
    fn silence_noise_an_inverted_and_a_cut_off_signal_give_nothing() {
        assert!(nxdn_c4fm_demodulate(&[], 48000.0).is_empty());
        assert!(nxdn_c4fm_demodulate(&vec![0.0; 9000], 48000.0).is_empty());
        let mut signal = nxdn_c4fm_modulate(&frames()[..1], 48000.0);
        assert!(nxdn_c4fm_demodulate(&signal[..signal.len() - 1000], 48000.0).is_empty());
        disturb(&mut signal, -1.0, 0.0, 0.0);
        assert!(nxdn_c4fm_demodulate(&signal, 48000.0).is_empty());
    }
}
