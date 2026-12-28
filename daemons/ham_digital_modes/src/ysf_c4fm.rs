// SPDX-License-Identifier: AGPL-3.0-or-later

//! C4FM modem for System Fusion at the baseband level: 4800 symbols per second, two bits per symbol, deviation
//! +2700, +900, -900, -2700 Hz for the dibits 01, 00, 10, 11, root raised cosine pulses (roll-off 0.2) at both
//! ends. A frame is the 480 symbols of `ysf_frame`, starting with its 20 symbol sync. The modulator's output is the
//! wanted frequency deviation in hertz, to drive an FM modulator; the demodulator takes an FM discriminator's output
//! (any linear scale, any constant offset). Our own code: the pulse is computed from its textbook formula; the
//! roll-off, level ratio and sync are facts checked against the MMDVM firmware (the hertz figures are the usual
//! published ones and are not checked). Tested only against itself,
//! never against a real radio; this module keys no transmitter.

use std::f32::consts::PI;

use crate::dmr_demod::dmr_dibit_level;
use crate::ysf_frame::{YSF_FRAME_LEN, YSF_SYNC};

const SYMBOL_RATE: f32 = 4800.0;
/// Hertz of deviation per symbol level: the outer levels (3) are 2700 Hz.
const HZ_PER_LEVEL: f32 = 900.0;
const ROLL_OFF: f32 = 0.2;
/// Symbols of pulse kept on each side of its centre.
const SPAN: f32 = 4.0;
const FRAME_SYMBOLS: usize = YSF_FRAME_LEN * 4;
const SYNC_SYMBOLS: usize = 20;
/// Least correlation with the sync pattern that counts as a sync.
const SYNC_THRESHOLD: f32 = 0.9;

/// One frame found in the signal.
#[derive(Debug, Clone, PartialEq)]
// [@ANCHOR: ham_digital_modes:YsfDemodFrame]
pub struct YsfDemodFrame {
    /// Sample index (rounded) of the centre of the first symbol.
    pub start: usize,
    /// Correlation with the sync pattern, 0 to 1.
    pub quality: f32,
    /// The 120 bytes as received, sync included, ready for `YsfFrame::parse`.
    pub bytes: [u8; YSF_FRAME_LEN],
}

fn level(bytes: &[u8], symbol: usize) -> f32 {
    dmr_dibit_level(bytes[symbol / 4] >> (6 - 2 * (symbol % 4)))
}

/// The root raised cosine pulse at `t` symbol times from its centre.
// [@ANCHOR: ham_digital_modes:ysf_c4fm_rrc]
fn rrc(t: f32) -> f32 {
    let a = ROLL_OFF;
    if t.abs() < 1e-4 {
        return 1.0 - a + 4.0 * a / PI;
    }
    if (t.abs() - 1.0 / (4.0 * a)).abs() < 1e-4 {
        let q = PI / (4.0 * a);
        return a / 2f32.sqrt() * ((1.0 + 2.0 / PI) * q.sin() + (1.0 - 2.0 / PI) * q.cos());
    }
    ((PI * t * (1.0 - a)).sin() + 4.0 * a * t * (PI * t * (1.0 + a)).cos())
        / (PI * t * (1.0 - (4.0 * a * t).powi(2)))
}

/// The baseband for `frames` sent back to back, at `sample_rate` Hz (at least 2 samples per symbol; empty below
/// that), in hertz of deviation. Symbol `k` is centred at sample `(k + 4) * sample_rate / 4800`: the output starts
/// with the rise of the first pulse and ends with the fall of the last.
// [@ANCHOR: ham_digital_modes:ysf_c4fm_modulate]
pub fn ysf_c4fm_modulate(frames: &[[u8; YSF_FRAME_LEN]], sample_rate: f32) -> Vec<f32> {
    let sps = sample_rate / SYMBOL_RATE;
    if sps < 2.0 || frames.is_empty() {
        return Vec::new();
    }
    let values: Vec<f32> = (0..frames.len() * FRAME_SYMBOLS)
        .map(|k| level(&frames[k / FRAME_SYMBOLS], k % FRAME_SYMBOLS) * HZ_PER_LEVEL)
        .collect();
    rrc_shape(&values, sps)
}

/// One root raised cosine pulse per value, `sps` samples apart, the first centred `SPAN` symbols in.
// [@ANCHOR: ham_digital_modes:c4fm_rrc_shape]
pub(crate) fn rrc_shape(values: &[f32], sps: f32) -> Vec<f32> {
    let mut out = vec![0.0; ((values.len() as f32 + 2.0 * SPAN) * sps).ceil() as usize];
    for (k, &value) in values.iter().enumerate() {
        let centre = (k as f32 + SPAN) * sps;
        let from = ((centre - SPAN * sps).ceil().max(0.0)) as usize;
        let to = ((centre + SPAN * sps) as usize).min(out.len() - 1);
        for (n, v) in out.iter_mut().enumerate().take(to + 1).skip(from) {
            *v += value * rrc((n as f32 - centre) / sps);
        }
    }
    out
}

/// The receive filter: the same pulse, unit gain at zero frequency, edges held at the end samples.
// [@ANCHOR: ham_digital_modes:ysf_c4fm_matched_filter]
pub(crate) fn matched_filter(samples: &[f32], sps: f32) -> Vec<f32> {
    let half = (SPAN * sps) as isize;
    let taps: Vec<f32> = (-half..=half).map(|n| rrc(n as f32 / sps)).collect();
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
// [@ANCHOR: ham_digital_modes:ysf_c4fm_at]
fn at(samples: &[f32], pos: f32) -> f32 {
    let i = (pos as usize).min(samples.len() - 1);
    let next = samples[(i + 1).min(samples.len() - 1)];
    samples[i] + (next - samples[i]) * (pos - i as f32)
}

/// Least squares fit `x = a * target + c` over the sync symbols starting at `pos`: (correlation, a, c).
// [@ANCHOR: ham_digital_modes:ysf_c4fm_fit]
fn fit(x: &[f32], pos: f32, sps: f32) -> Option<(f32, f32, f32)> {
    if pos < 0.0 || pos + (SYNC_SYMBOLS - 1) as f32 * sps > (x.len() - 1) as f32 {
        return None;
    }
    let n = SYNC_SYMBOLS as f32;
    let (mut st, mut sv, mut stt, mut svv, mut stv) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for k in 0..SYNC_SYMBOLS {
        let (t, v) = (level(&YSF_SYNC, k), at(x, pos + k as f32 * sps));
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

/// Find the frames in `samples` (discriminator output at `sample_rate` Hz, at least 2 samples per symbol): matched
/// filter, sync search by correlation, symbol timing from the correlation peak, level and offset fitted on the sync,
/// then hard slicing. Only frames that lie wholly inside `samples` are returned. An inverted signal is not found.
// [@ANCHOR: ham_digital_modes:ysf_c4fm_demodulate]
pub fn ysf_c4fm_demodulate(samples: &[f32], sample_rate: f32) -> Vec<YsfDemodFrame> {
    let sps = sample_rate / SYMBOL_RATE;
    let mut out = Vec::new();
    if sps < 2.0 || samples.is_empty() {
        return out;
    }
    let x = matched_filter(samples, sps);
    let score = |i: usize| fit(&x, i as f32, sps).map_or(0.0, |f| f.0);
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
        let end = p + (FRAME_SYMBOLS - 1) as f32 * sps;
        match fit(&x, p, sps) {
            Some((quality, a, c)) if end <= (x.len() - 1) as f32 => {
                let mut bytes = [0u8; YSF_FRAME_LEN];
                for k in 0..FRAME_SYMBOLS {
                    let v = (at(&x, p + k as f32 * sps) - c) / a;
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
                out.push(YsfDemodFrame {
                    start: p.round() as usize,
                    quality,
                    bytes,
                });
                // Skip to just before the next frame could start.
                i = best + ((FRAME_SYMBOLS - 2) as f32 * sps) as usize;
            }
            _ => i = best + 1,
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ysf_fich::YsfFich;
    use crate::ysf_frame::YsfFrame;

    fn frame(number: u8) -> [u8; YSF_FRAME_LEN] {
        let mut fich = YsfFich::default();
        fich.set_dgid(7);
        fich.set_frame_number(number);
        let mut seed = u32::from(number) + 1;
        let mut blocks = [[0u8; 18]; 5];
        for b in blocks.iter_mut().flatten() {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            *b = (seed >> 24) as u8;
        }
        YsfFrame {
            fich_air: fich.encode_air(),
            blocks,
        }
        .to_bytes()
    }

    /// Uniform deterministic noise, `peak` hertz either side.
    fn disturb(signal: &mut [f32], gain: f32, offset: f32, peak: f32) {
        let mut seed = 12345u32;
        for v in signal {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let r = (seed >> 8) as f32 / (1u32 << 23) as f32 - 1.0;
            *v = *v * gain + offset + r * peak;
        }
    }

    // Tests [@ANCHOR: ham_digital_modes:ysf_c4fm_modulate]
    // Tests [@ANCHOR: ham_digital_modes:ysf_c4fm_rrc]
    // Tests [@ANCHOR: ham_digital_modes:ysf_c4fm_matched_filter]
    #[test]
    fn the_pulse_has_the_stated_deviation_and_no_intersymbol_interference() {
        assert!(ysf_c4fm_modulate(&[frame(0)], 9000.0).is_empty());
        assert!(ysf_c4fm_modulate(&[], 48000.0).is_empty());
        let bytes = frame(0);
        let sent = ysf_c4fm_modulate(&[bytes], 48000.0);
        assert_eq!(sent.len(), (FRAME_SYMBOLS + 8) * 10);
        let received = matched_filter(&sent, 10.0);
        // Transmit and receive pulses together make a raised cosine: each symbol centre holds one level only.
        let gain = received[40] / (level(&bytes, 0) * HZ_PER_LEVEL);
        for k in 0..FRAME_SYMBOLS {
            let v = received[(k + 4) * 10] / gain / HZ_PER_LEVEL;
            assert!((v - level(&bytes, k)).abs() < 0.3, "symbol {k}: {v}");
        }
        let peak = sent.iter().fold(0f32, |m, v| m.max(v.abs()));
        assert!(peak > 2700.0 && peak < 5000.0, "{peak}");
    }

    // Tests [@ANCHOR: ham_digital_modes:ysf_c4fm_demodulate]
    // Tests [@ANCHOR: ham_digital_modes:YsfDemodFrame]
    // Tests [@ANCHOR: ham_digital_modes:ysf_c4fm_at]
    // Tests [@ANCHOR: ham_digital_modes:ysf_c4fm_fit]
    #[test]
    fn frames_come_back_bit_exact_through_gain_offset_and_noise_at_several_rates() {
        let frames = [frame(0), frame(1), frame(2)];
        for sample_rate in [24000.0f32, 48000.0, 50000.0] {
            let sps = sample_rate / SYMBOL_RATE;
            let mut signal = vec![0.0; 137];
            signal.extend(ysf_c4fm_modulate(&frames, sample_rate));
            signal.extend(vec![0.0; 200]);
            disturb(&mut signal, 0.001, 0.4, 0.5);
            let got = ysf_c4fm_demodulate(&signal, sample_rate);
            assert_eq!(got.len(), 3, "rate {sample_rate}");
            for (k, (g, sent)) in got.iter().zip(&frames).enumerate() {
                assert_eq!(&g.bytes, sent, "rate {sample_rate} frame {k}");
                let start = 137.0 + (SPAN + (k * FRAME_SYMBOLS) as f32) * sps;
                assert!((g.start as f32 - start).abs() <= 1.5, "rate {sample_rate}");
                assert!(g.quality > 0.95);
            }
        }
    }

    #[test]
    fn silence_noise_an_inverted_and_a_cut_off_signal_give_nothing() {
        assert!(ysf_c4fm_demodulate(&[], 48000.0).is_empty());
        assert!(ysf_c4fm_demodulate(&vec![0.0; 6000], 48000.0).is_empty());
        let mut noise = vec![0.0; 20000];
        disturb(&mut noise, 1.0, 0.0, 2700.0);
        assert!(ysf_c4fm_demodulate(&noise, 48000.0).is_empty());
        let mut signal = ysf_c4fm_modulate(&[frame(0)], 48000.0);
        assert!(ysf_c4fm_demodulate(&signal[..signal.len() - 500], 48000.0).is_empty());
        disturb(&mut signal, -1.0, 0.0, 0.0);
        assert!(ysf_c4fm_demodulate(&signal, 48000.0).is_empty());
    }
}
