//! 4FSK demodulator for DMR (ETSI TS 102 361-1): 4800 symbols per second, two bits per symbol, a burst is 132 symbols (264
//! bits, 30 ms) with a 24 symbol sync in the middle. Input is the output of an FM discriminator (any linear scale, any
//! constant offset), sampled at a multiple of 4800 Hz or near it. The nominal symbol levels are +3, +1, -1, -3 (deviation
//! +1944, +648, -648, -1944 Hz) carrying the dibits 01, 00, 10, 11. Our own code written from the open standard.

use crate::dmr_burst::{DmrSync, SYNCS};

/// Symbols per burst, and where the sync starts inside it.
const BURST_SYMBOLS: usize = 132;
const SYNC_START: usize = 54;
const SYNC_SYMBOLS: usize = 24;
/// Least correlation with a sync pattern that counts as a sync.
const SYNC_THRESHOLD: f32 = 0.85;

/// One burst found in the signal.
#[derive(Debug, Clone, Copy, PartialEq)]
// [@ANCHOR: ham_digital_modes:DmrDemodBurst]
pub struct DmrDemodBurst {
    /// Sample index (fractional samples rounded) of the first symbol of the burst.
    pub start: usize,
    /// The sync pattern that was matched.
    pub sync: DmrSync,
    /// Correlation with the sync pattern, 0 to 1.
    pub quality: f32,
    /// The 264 bits, first bit most significant, ready for `dmr_burst_decode`.
    pub bytes: [u8; 33],
}

/// Ideal symbol level (+3, +1, -1, -3) of a dibit.
// [@ANCHOR: ham_digital_modes:dmr_dibit_level]
pub fn dmr_dibit_level(dibit: u8) -> f32 {
    match dibit & 3 {
        0b01 => 3.0,
        0b00 => 1.0,
        0b10 => -1.0,
        _ => -3.0,
    }
}

// [@ANCHOR: ham_digital_modes:dmr_demod_at]
/// The sample at fractional position `pos`, by linear interpolation; none outside the signal.
fn at(samples: &[f32], pos: f32) -> Option<f32> {
    if pos < 0.0 || pos > (samples.len() - 1) as f32 {
        return None;
    }
    let i = pos as usize;
    let f = pos - i as f32;
    let next = samples[(i + 1).min(samples.len() - 1)];
    Some(samples[i] + (next - samples[i]) * f)
}

// [@ANCHOR: ham_digital_modes:dmr_sync_score]
/// The nearest sync pattern's 24 target levels, and the best correlation (Pearson, so gain and offset drop out) of the 24
/// symbols centred from `pos` on, one symbol `sps` samples apart.
fn sync_score(
    samples: &[f32],
    pos: f32,
    sps: f32,
    targets: &[[f32; SYNC_SYMBOLS]],
) -> Option<(usize, f32)> {
    let mut x = [0f32; SYNC_SYMBOLS];
    for (k, v) in x.iter_mut().enumerate() {
        *v = at(samples, pos + k as f32 * sps)?;
    }
    let mean = x.iter().sum::<f32>() / SYNC_SYMBOLS as f32;
    let norm = x
        .iter()
        .map(|v| (v - mean) * (v - mean))
        .sum::<f32>()
        .sqrt();
    if norm < 1e-6 {
        return None;
    }
    targets
        .iter()
        .enumerate()
        .map(|(n, t)| {
            (
                n,
                x.iter().zip(t).map(|(v, w)| (v - mean) * w).sum::<f32>() / norm,
            )
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
}

/// Find the bursts in `samples` (discriminator output at `sample_rate` Hz, at least 2 samples per symbol): sync search by
/// correlation at every sample position, symbol timing from the correlation peak, level and offset fitted on the sync
/// symbols, then hard slicing. Only bursts that lie wholly inside `samples` are returned.
// [@ANCHOR: ham_digital_modes:dmr_demod]
pub fn dmr_demod(samples: &[f32], sample_rate: f32) -> Vec<DmrDemodBurst> {
    let sps = sample_rate / 4800.0;
    let mut out = Vec::new();
    if sps < 2.0 || samples.len() < 2 {
        return out;
    }
    // Zero mean, unit length target vectors for the eight sync patterns.
    let levels: Vec<[f32; SYNC_SYMBOLS]> = SYNCS
        .iter()
        .map(|&(_, pat, _)| {
            let mut t = [0f32; SYNC_SYMBOLS];
            for (k, v) in t.iter_mut().enumerate() {
                *v = dmr_dibit_level((pat >> (46 - 2 * k) & 3) as u8);
            }
            t
        })
        .collect();
    let targets: Vec<[f32; SYNC_SYMBOLS]> = levels
        .iter()
        .map(|t| {
            let mean = t.iter().sum::<f32>() / SYNC_SYMBOLS as f32;
            let norm = t
                .iter()
                .map(|v| (v - mean) * (v - mean))
                .sum::<f32>()
                .sqrt();
            t.map(|v| (v - mean) / norm)
        })
        .collect();
    let score = |i: usize| sync_score(samples, i as f32, sps, &targets);
    let mut i = 0;
    while i < samples.len() {
        let Some((_, s)) = score(i).filter(|&(_, s)| s >= SYNC_THRESHOLD) else {
            i += 1;
            continue;
        };
        // Climb to the correlation peak within the next symbol.
        let (mut best, mut best_s) = (i, s);
        let window = sps.ceil() as usize;
        for j in i + 1..(i + window).min(samples.len()) {
            if let Some((_, sj)) = score(j) {
                if sj > best_s {
                    (best, best_s) = (j, sj);
                }
            }
        }
        // Parabolic refinement of the peak position.
        let side = |j: usize| score(j).map_or(0.0, |v| v.1);
        let (l, r) = (side(best.wrapping_sub(1)), side(best + 1));
        let denom = l - 2.0 * best_s + r;
        let frac = if best > 0 && denom < -1e-6 {
            (0.5 * (l - r) / denom).clamp(-0.5, 0.5)
        } else {
            0.0
        };
        let p = best as f32 + frac;
        let next = best + (SYNC_SYMBOLS as f32 * sps) as usize;
        let (kind, _) = score(best).unwrap();
        let first = p - SYNC_START as f32 * sps;
        let last = p + (BURST_SYMBOLS - SYNC_START - 1) as f32 * sps;
        if first >= 0.0 && last <= (samples.len() - 1) as f32 {
            // Least squares x = a*t + c over the sync symbols, then slice all symbols.
            let t = &levels[kind];
            let x: Vec<f32> = (0..SYNC_SYMBOLS)
                .map(|k| at(samples, p + k as f32 * sps).unwrap())
                .collect();
            let n = SYNC_SYMBOLS as f32;
            let (mt, mx) = (t.iter().sum::<f32>() / n, x.iter().sum::<f32>() / n);
            let a = t
                .iter()
                .zip(&x)
                .map(|(t, x)| (t - mt) * (x - mx))
                .sum::<f32>()
                / t.iter().map(|t| (t - mt) * (t - mt)).sum::<f32>();
            let c = mx - a * mt;
            let mut bytes = [0u8; 33];
            for k in 0..BURST_SYMBOLS {
                let v = (at(samples, first + k as f32 * sps).unwrap() - c) / a;
                let d: u8 = if v > 2.0 {
                    0b01
                } else if v > 0.0 {
                    0b00
                } else if v > -2.0 {
                    0b10
                } else {
                    0b11
                };
                bytes[k / 4] |= d << (6 - 2 * (k % 4));
            }
            out.push(DmrDemodBurst {
                start: first.round() as usize,
                sync: SYNCS[kind].0,
                quality: best_s,
                bytes,
            });
        }
        i = next.max(i + 1);
    }
    out
}

/// The demodulator for audio that arrives in pieces: push each piece as it comes and get the bursts it completes, once
/// each and in order, with `start` counted from the first sample ever pushed. It keeps just under one burst of signal.
// [@ANCHOR: ham_digital_modes:DmrDemodReceiver]
#[derive(Debug, Clone)]
pub struct DmrDemodReceiver {
    sample_rate: f32,
    buffer: Vec<f32>,
    /// Samples already dropped from the front of `buffer`.
    dropped: usize,
    /// The first sample at which another burst can start.
    next_start: usize,
}

impl DmrDemodReceiver {
    // [@ANCHOR: ham_digital_modes:dmr_demod_receiver_new]
    pub fn new(sample_rate: f32) -> Self {
        Self {
            sample_rate,
            buffer: Vec::new(),
            dropped: 0,
            next_start: 0,
        }
    }

    // [@ANCHOR: ham_digital_modes:dmr_demod_receiver_push]
    pub fn push(&mut self, samples: &[f32]) -> Vec<DmrDemodBurst> {
        self.buffer.extend_from_slice(samples);
        let sps = self.sample_rate / 4800.0;
        let mut out = dmr_demod(&self.buffer, self.sample_rate);
        for burst in &mut out {
            burst.start += self.dropped;
        }
        // Bursts are at least a burst apart: anything nearer than half of one is the last burst found again.
        out.retain(|b| {
            let new = b.start >= self.next_start;
            if new {
                self.next_start = b.start + (BURST_SYMBOLS as f32 / 2.0 * sps) as usize;
            }
            new
        });
        // A burst not yet wholly received started less than a burst (and the timing slack) ago.
        let keep = ((BURST_SYMBOLS + 2) as f32 * sps.max(0.0)).ceil() as usize;
        let drop = self.buffer.len().saturating_sub(keep);
        self.buffer.drain(..drop);
        self.dropped += drop;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dmr_burst::{dmr_burst_decode, DmrDataType, DmrPayload};

    /// The "DT Terminator with LC, empty" burst of the open MMDVM firmware (colour code 1).
    const PUBLISHED: [u8; 33] = [
        0x00, 0xCC, 0x01, 0x80, 0x01, 0x94, 0x01, 0x48, 0x08, 0xB0, 0x08, 0x80, 0x04, 0xAD, 0xFF,
        0x57, 0xD7, 0x5D, 0xF5, 0xD9, 0x65, 0x90, 0x01, 0x78, 0x00, 0xD0, 0x08, 0x40, 0x14, 0x00,
        0x0D, 0x80, 0x15,
    ];

    fn dibits(b: &[u8; 33]) -> Vec<u8> {
        (0..132)
            .map(|s| (b[s / 4] >> (6 - 2 * (s % 4))) & 3)
            .collect()
    }

    /// Synthetic transmitter: bursts back to back with `gap` idle symbols before, one rectangular symbol pulse smoothed over
    /// `sps` samples, then gain, offset and a tiny deterministic noise. `phase` shifts the timing by fractions of a sample.
    fn modulate(
        bursts: &[[u8; 33]],
        sps: f32,
        lead: usize,
        gain: f32,
        offset: f32,
        noise: f32,
    ) -> Vec<f32> {
        let mut levels: Vec<f32> = vec![0.0; lead];
        for b in bursts {
            levels.extend(dibits(b).into_iter().map(dmr_dibit_level));
        }
        levels.extend(vec![0.0; 40]);
        let n = (levels.len() as f32 * sps) as usize;
        let mut seed = 12345u32;
        (0..n)
            .map(|i| {
                let t = (i as f32 + 0.5) / sps;
                // linear interpolation between symbol centres is a crude band limit
                let x = t - 0.5;
                let k = x.floor().max(0.0) as usize;
                let f = (x - k as f32).clamp(0.0, 1.0);
                let a = levels[k.min(levels.len() - 1)];
                let c = levels[(k + 1).min(levels.len() - 1)];
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let r = (seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5;
                (a + (c - a) * f) * gain + offset + r * noise
            })
            .collect()
    }

    // Tests [@ANCHOR: ham_digital_modes:dmr_dibit_level]
    #[test]
    fn dibit_levels_follow_the_standard_and_every_sync_uses_only_the_outer_levels() {
        assert_eq!(dmr_dibit_level(0b01), 3.0);
        assert_eq!(dmr_dibit_level(0b00), 1.0);
        assert_eq!(dmr_dibit_level(0b10), -1.0);
        assert_eq!(dmr_dibit_level(0b11), -3.0);
        for (_, pattern, _) in SYNCS {
            for s in 0..24 {
                assert!(dmr_dibit_level((pattern >> (46 - 2 * s) & 3) as u8).abs() == 3.0);
            }
        }
    }

    // Tests [@ANCHOR: ham_digital_modes:dmr_demod]
    // Tests [@ANCHOR: ham_digital_modes:DmrDemodBurst]
    #[test]
    fn the_published_burst_comes_back_bit_exact_at_several_rates() {
        for sps in [4.0f32, 5.0, 10.0, 10.4] {
            let sig = modulate(&[PUBLISHED], sps, 30, 1.0, 0.0, 0.0);
            let got = dmr_demod(&sig, 4800.0 * sps);
            assert_eq!(got.len(), 1, "sps {sps}");
            assert_eq!(got[0].bytes, PUBLISHED, "sps {sps}");
            assert_eq!(got[0].sync, DmrSync::BsData);
            assert!(
                (got[0].start as f32 - 30.0 * sps).abs() <= sps / 2.0 + 1.0,
                "start at sps {sps}"
            );
        }
    }

    #[test]
    fn gain_offset_and_noise_do_not_matter_and_decode_reaches_the_slot_type() {
        let sig = modulate(&[PUBLISHED], 10.0, 17, 0.37, 0.9, 0.25);
        let got = dmr_demod(&sig, 48000.0);
        assert_eq!(got.len(), 1);
        let d = dmr_burst_decode(&got[0].bytes).unwrap();
        assert_eq!(d.slot_type, Some((1, DmrDataType::TerminatorWithLc)));
        assert_eq!(
            d.payload,
            DmrPayload::LinkControl {
                lc: [0; 9],
                corrected: 0
            }
        );
    }

    #[test]
    fn three_bursts_in_a_row_and_a_voice_sync_are_all_found_in_order() {
        let mut voice = PUBLISHED;
        // replace the sync (bits 108..156 = bytes 13.5..19.5) with the BS voice sync 755FD7DF75F7
        let sync: u64 = 0x755f_d7df_75f7;
        for n in 0..48 {
            let i = 108 + n;
            let m = 0x80u8 >> (i % 8);
            if sync >> (47 - n) & 1 == 1 {
                voice[i / 8] |= m
            } else {
                voice[i / 8] &= !m
            }
        }
        let sig = modulate(&[PUBLISHED, voice, PUBLISHED], 10.0, 9, 1.0, 0.0, 0.2);
        let got = dmr_demod(&sig, 48000.0);
        assert_eq!(got.len(), 3);
        assert_eq!(got[0].bytes, PUBLISHED);
        assert_eq!(got[1].bytes, voice);
        assert_eq!(got[1].sync, DmrSync::BsAudio);
        assert_eq!(got[2].bytes, PUBLISHED);
        assert!(got[0].start < got[1].start && got[1].start < got[2].start);
    }

    #[test]
    fn silence_noise_and_a_cut_off_burst_give_nothing() {
        assert!(dmr_demod(&[], 48000.0).is_empty());
        assert!(dmr_demod(&vec![0.0; 5000], 48000.0).is_empty());
        let noise: Vec<f32> = (0..20000u32)
            .map(|i| ((i.wrapping_mul(2654435761) >> 13) % 7) as f32 - 3.0)
            .collect();
        assert!(dmr_demod(&noise, 48000.0).is_empty());
        let sig = modulate(&[PUBLISHED], 10.0, 30, 1.0, 0.0, 0.0);
        assert!(dmr_demod(&sig[..sig.len() - 700], 48000.0).is_empty());
    }

    // Tests [@ANCHOR: ham_digital_modes:DmrDemodReceiver]
    // Tests [@ANCHOR: ham_digital_modes:dmr_demod_receiver_new]
    // Tests [@ANCHOR: ham_digital_modes:dmr_demod_receiver_push]
    #[test]
    fn pieces_of_any_size_give_the_same_bursts_once_each() {
        for sps in [5.0f32, 10.4] {
            // Back to back, then a pause, then more.
            let mut sig = modulate(&[PUBLISHED; 5], sps, 40, 0.5, 0.2, 0.1);
            sig.extend(modulate(&[PUBLISHED; 3], sps, 333, 0.5, 0.2, 0.1));
            let whole = dmr_demod(&sig, 4800.0 * sps);
            assert_eq!(whole.len(), 8);
            for piece in [1, 7, 160, 960, 1_441, sig.len()] {
                let mut rx = DmrDemodReceiver::new(4800.0 * sps);
                let got: Vec<_> = sig.chunks(piece).flat_map(|c| rx.push(c)).collect();
                assert_eq!(got.len(), whole.len(), "sps {sps}, piece {piece}");
                for (g, w) in got.iter().zip(&whole) {
                    assert_eq!((g.bytes, g.sync), (w.bytes, w.sync));
                    assert!(g.start.abs_diff(w.start) <= 1, "{} {}", g.start, w.start);
                }
                assert!(rx.buffer.len() <= (134.0 * sps).ceil() as usize);
            }
        }
    }

    // Tests [@ANCHOR: ham_digital_modes:dmr_demod_at]
    #[test]
    fn at_interpolates_inside_the_signal_only() {
        let s = [1.0f32, 3.0];
        assert_eq!(at(&s, 0.5), Some(2.0));
        assert_eq!(at(&s, 1.0), Some(3.0));
        assert_eq!(at(&s, -0.1), None);
        assert_eq!(at(&s, 1.1), None);
    }

    // Tests [@ANCHOR: ham_digital_modes:dmr_sync_score]
    #[test]
    fn sync_score_picks_the_pattern_whatever_the_gain_and_offset() {
        let mut targets = [[0f32; SYNC_SYMBOLS]; 2];
        let unit = (SYNC_SYMBOLS as f32).sqrt().recip();
        targets[0] = std::array::from_fn(|k| if k % 2 == 0 { unit } else { -unit });
        targets[1] = std::array::from_fn(|k| if k < SYNC_SYMBOLS / 2 { unit } else { -unit });
        let samples: Vec<f32> = targets[1].iter().map(|t| 7.0 * t + 2.0).collect();
        let (pattern, score) = sync_score(&samples, 0.0, 1.0, &targets).unwrap();
        assert_eq!(pattern, 1);
        assert!((score - 1.0).abs() < 1e-5, "{score}");
        assert_eq!(sync_score(&samples, 1.0, 1.0, &targets), None);
        assert_eq!(sync_score(&[2.0; SYNC_SYMBOLS], 0.0, 1.0, &targets), None);
    }
}
