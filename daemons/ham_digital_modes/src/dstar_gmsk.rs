// SPDX-License-Identifier: AGPL-3.0-or-later

//! D-STAR's GMSK modem at baseband: 4800 bit/s, Gaussian filter BT = 0.5. The output of [`dstar_gmsk_modulate`] is the
//! frequency waveform (what drives an FM modulator's data input) and the input of [`dstar_gmsk_demod`] is an FM
//! discriminator's output; a 1 bit is the negative level, as G4KLX's MMDVM has it (read for the fact only). The bits
//! are those of [`crate::dstar_frame`], whose receiver accepts either polarity. No radio or audio device is touched.
//! Our own implementation.

const BIT_RATE: f32 = 4800.0;
/// `2 * pi * BT / sqrt(2 ln 2)` for BT = 0.5: the steepness of the Gaussian filtered edges, per bit time.
const EDGE: f64 = 2.668;
/// Bits over which the receiver estimates the discriminator's offset.
const OFFSET_BITS: usize = 128;
/// Part of the timing error removed at each zero crossing.
const TIMING_GAIN: f32 = 0.15;

/// The waveform for `bits`, between -1 and 1, at `sample_rate` Hz. Empty below 2 samples per bit.
// [@ANCHOR: ham_digital_modes:dstar_gmsk_modulate]
pub fn dstar_gmsk_modulate(bits: &[bool], sample_rate: f32) -> Vec<f32> {
    let sps = f64::from(sample_rate / BIT_RATE);
    if sps < 2.0 || bits.is_empty() {
        return Vec::new();
    }
    let n = (bits.len() as f64 * sps) as usize;
    (0..n)
        .map(|i| {
            let t = (i as f64 + 0.5) / sps;
            let here = (t as usize).min(bits.len() - 1);
            // A bit's filtered pulse is negligible more than two bit times away.
            let near = here.saturating_sub(2)..(here + 3).min(bits.len());
            near.map(|k| {
                let x = t - k as f64;
                // The first and last bits are held, so the ends do not ramp from zero.
                let rise = if k == 0 { 1.0 } else { libm::erf(EDGE * x) };
                let fall = if k + 1 == bits.len() {
                    -1.0
                } else {
                    libm::erf(EDGE * (x - 1.0))
                };
                let level = if bits[k] { -1.0 } else { 1.0 };
                level * 0.5 * (rise - fall)
            })
            .sum::<f64>() as f32
        })
        .collect()
}

/// The mean of each sample and its neighbours, `len` samples in all.
// [@ANCHOR: ham_digital_modes:dstar_smooth]
fn smooth(samples: &[f32], len: usize) -> Vec<f32> {
    let mut sum = vec![0f64; samples.len() + 1];
    for (i, &s) in samples.iter().enumerate() {
        sum[i + 1] = sum[i] + f64::from(s);
    }
    (0..samples.len())
        .map(|i| {
            let a = i.saturating_sub(len / 2);
            let b = (i + len - len / 2).min(samples.len());
            ((sum[b] - sum[a]) / (b - a) as f64) as f32
        })
        .collect()
}

/// Takes the offset out of each block: the midpoint between the mean of the samples above the block's mean and the mean of
/// those below, so that an unequal number of ones and zeros does not move it.
// [@ANCHOR: ham_digital_modes:dstar_remove_offset]
fn remove_offset(samples: &mut [f32], block: usize) {
    for part in samples.chunks_mut(block.max(1)) {
        let mean = part.iter().sum::<f32>() / part.len() as f32;
        let (mut hi, mut n_hi, mut lo, mut n_lo) = (0f32, 0u32, 0f32, 0u32);
        for &s in part.iter() {
            if s > mean {
                (hi, n_hi) = (hi + s, n_hi + 1);
            } else {
                (lo, n_lo) = (lo + s, n_lo + 1);
            }
        }
        let mid = if n_hi > 0 && n_lo > 0 {
            (hi / n_hi as f32 + lo / n_lo as f32) / 2.0
        } else {
            mean
        };
        for s in part {
            *s -= mid;
        }
    }
}

/// Hard bits from discriminator samples at `sample_rate` Hz, any linear scale, with a constant or slowly moving offset.
/// The bit clock follows the zero crossings. Noise alone also gives bits; the frame sync is what tells them apart.
// [@ANCHOR: ham_digital_modes:dstar_gmsk_demod]
pub fn dstar_gmsk_demod(samples: &[f32], sample_rate: f32) -> Vec<bool> {
    let sps = sample_rate / BIT_RATE;
    let mut bits = Vec::new();
    if sps < 2.0 || !sps.is_finite() {
        return bits;
    }
    let mut x = smooth(samples, (sps * 0.7).round() as usize);
    remove_offset(&mut x, (sps * OFFSET_BITS as f32) as usize);
    let step = 1.0 / sps;
    // Position within the bit, 0 at its start; the decision is taken as it passes the middle.
    let mut phase = step / 2.0;
    let mut previous = 0f32;
    for (i, &v) in x.iter().enumerate() {
        if i > 0 && (v < 0.0) != (previous < 0.0) {
            // Where between the two samples the crossing was.
            let since = v / (v - previous);
            let error = phase - since * step;
            let error = error - error.round();
            phase -= TIMING_GAIN * error;
        }
        let next = phase + step;
        if phase < 0.5 && next >= 0.5 {
            let f = (0.5 - phase) / step;
            let after = x.get(i + 1).copied().unwrap_or(v);
            bits.push(v + (after - v) * f < 0.0);
        }
        phase = next;
        if phase >= 1.0 {
            phase -= 1.0;
        }
        previous = v;
    }
    bits
}

/// [`dstar_gmsk_demod`] for audio that arrives in pieces: the same bits, one offset block late.
// [@ANCHOR: ham_digital_modes:DStarGmskStream]
pub struct DStarGmskStream {
    /// Samples per bit, and the smoothing and offset lengths in samples.
    sps: f32,
    smooth: usize,
    block: usize,
    /// Samples not yet put through the offset block, after `behind` already used ones kept for the smoothing.
    raw: Vec<f32>,
    behind: usize,
    /// The last filtered sample, held until the one after it is known.
    held: Option<f32>,
    phase: f32,
    previous: Option<f32>,
}

impl DStarGmskStream {
    /// `None` when the sample rate is too low for the bit rate.
    // [@ANCHOR: ham_digital_modes:dstar_gmsk_stream_new]
    pub fn new(sample_rate: f32) -> Option<Self> {
        let sps = sample_rate / BIT_RATE;
        (sps >= 2.0 && sps.is_finite()).then(|| Self {
            sps,
            smooth: ((sps * 0.7).round() as usize).max(1),
            block: ((sps * OFFSET_BITS as f32) as usize).max(1),
            raw: Vec::new(),
            behind: 0,
            held: None,
            phase: 1.0 / sps / 2.0,
            previous: None,
        })
    }

    /// The bits that the audio so far settles.
    // [@ANCHOR: ham_digital_modes:dstar_gmsk_stream_push]
    pub fn push(&mut self, samples: &[f32]) -> Vec<bool> {
        self.raw.extend_from_slice(samples);
        let mut bits = Vec::new();
        // The smoothing of a block's last sample looks this far past it.
        let ahead = self.smooth - self.smooth / 2 - 1;
        while self.raw.len() >= self.behind + self.block + ahead {
            self.take(self.block, &mut bits);
        }
        bits
    }

    /// The bits of what is left when the audio ends.
    // [@ANCHOR: ham_digital_modes:dstar_gmsk_stream_finish]
    pub fn finish(mut self) -> Vec<bool> {
        let mut bits = Vec::new();
        while self.raw.len() > self.behind {
            self.take(self.block.min(self.raw.len() - self.behind), &mut bits);
        }
        if let Some(v) = self.held.take() {
            self.clock(v, v, &mut bits);
        }
        bits
    }

    /// Filters the next `n` samples and clocks all but the last.
    // [@ANCHOR: ham_digital_modes:dstar_gmsk_stream_take]
    fn take(&mut self, n: usize, bits: &mut Vec<bool>) {
        let (len, end) = (self.smooth, self.raw.len());
        let mut part: Vec<f32> = (self.behind..self.behind + n)
            .map(|i| {
                let w = &self.raw[i.saturating_sub(len / 2)..(i + len - len / 2).min(end)];
                (w.iter().map(|&s| f64::from(s)).sum::<f64>() / w.len() as f64) as f32
            })
            .collect();
        remove_offset(&mut part, self.block);
        for v in part {
            if let Some(before) = self.held.replace(v) {
                self.clock(before, v, bits);
            }
        }
        let used = self.behind + n;
        self.behind = used.min(len / 2);
        self.raw.drain(..used - self.behind);
    }

    /// The bit clock over one sample `v`, `after` being the next.
    // [@ANCHOR: ham_digital_modes:dstar_gmsk_stream_clock]
    fn clock(&mut self, v: f32, after: f32, bits: &mut Vec<bool>) {
        let step = 1.0 / self.sps;
        if let Some(previous) = self.previous {
            if (v < 0.0) != (previous < 0.0) {
                let since = v / (v - previous);
                let error = self.phase - since * step;
                let error = error - error.round();
                self.phase -= TIMING_GAIN * error;
            }
        }
        let next = self.phase + step;
        if self.phase < 0.5 && next >= 0.5 {
            let f = (0.5 - self.phase) / step;
            bits.push(v + (after - v) * f < 0.0);
        }
        self.phase = if next >= 1.0 { next - 1.0 } else { next };
        self.previous = Some(v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dstar::DStarHeader;
    use crate::dstar_frame::{
        dstar_receive, dstar_transmission_bits, DStarFrame, DStarRxEvent, DSTAR_DATA_SYNC,
    };
    use crate::wspr::add_awgn;

    fn transmission() -> (Vec<bool>, Vec<DStarRxEvent>) {
        let header = DStarHeader {
            flags: [0; 3],
            rpt2: "DIRECT".into(),
            rpt1: "DIRECT".into(),
            ur_call: "CQCQCQ".into(),
            my_call: "K6BP".into(),
            my_call_suffix: "TEST".into(),
        };
        let mut seed = 1u32;
        let mut random = move || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 24) as u8
        };
        let frames: Vec<DStarFrame> = (0..100)
            .map(|i| DStarFrame {
                ambe: std::array::from_fn(|_| random()),
                slow_data: if i % 21 == 0 {
                    DSTAR_DATA_SYNC
                } else {
                    std::array::from_fn(|_| random())
                },
            })
            .collect();
        let bits = dstar_transmission_bits(&header, &frames).unwrap();
        let mut want = vec![DStarRxEvent::Header(header)];
        want.extend(
            frames
                .iter()
                .enumerate()
                .map(|(i, &frame)| DStarRxEvent::Frame {
                    seq: (i % 21) as u8,
                    frame,
                }),
        );
        want.push(DStarRxEvent::End);
        (bits, want)
    }

    fn noisy(wave: &[f32], snr_db: f64, offset: f32) -> Vec<f32> {
        let pcm: Vec<i16> = wave
            .iter()
            .map(|&v| ((v + offset) * 8000.0) as i16)
            .collect();
        add_awgn(&pcm, snr_db, 7)
            .into_iter()
            .map(f32::from)
            .collect()
    }

    #[test]
    // Tests [@ANCHOR: ham_digital_modes:dstar_gmsk_modulate]
    fn the_waveform_has_the_gaussian_shape() {
        let w = dstar_gmsk_modulate(&[false, false, false, true, false, false, false], 48000.0);
        assert_eq!(w.len(), 70);
        assert!((w[0] - 1.0).abs() < 1e-6 && (w[69] - 1.0).abs() < 1e-6);
        // A lone 1 bit between zeros does not quite reach full deviation at BT = 0.5.
        let peak = w[30..40].iter().copied().fold(f32::MAX, f32::min);
        assert!((-0.95..-0.85).contains(&peak), "{peak}");
        assert!(
            (w[29] + w[30]).abs() < 0.2,
            "the edge is at the bit boundary"
        );
        assert!(dstar_gmsk_modulate(&[true], 9000.0).is_empty());
    }

    #[test]
    // Tests [@ANCHOR: ham_digital_modes:dstar_remove_offset]
    // Tests [@ANCHOR: ham_digital_modes:dstar_smooth]
    // Tests [@ANCHOR: ham_digital_modes:dstar_gmsk_demod]
    fn header_and_voice_survive_the_modem_with_noise_and_offset() {
        let (bits, want) = transmission();
        for rate in [24000.0, 48000.0] {
            let heard = noisy(&dstar_gmsk_modulate(&bits, rate), 12.0, 0.4);
            assert_eq!(
                dstar_receive(&dstar_gmsk_demod(&heard, rate)),
                want,
                "{rate}"
            );
        }
    }

    #[test]
    // Tests [@ANCHOR: ham_digital_modes:dstar_gmsk_demod]
    fn a_receiver_clock_200_ppm_off_is_followed_and_nothing_gives_nothing() {
        let (bits, want) = transmission();
        for error in [0.9998f32, 1.0002] {
            let heard = noisy(&dstar_gmsk_modulate(&bits, 48000.0 * error), 15.0, 0.0);
            assert_eq!(
                dstar_receive(&dstar_gmsk_demod(&heard, 48000.0)),
                want,
                "{error}"
            );
        }
        assert!(dstar_gmsk_demod(&[], 48000.0).is_empty());
        assert!(dstar_gmsk_demod(&[1.0; 100], 0.0).is_empty());
        let hiss = noisy(&vec![0.0; 100], 0.0, 0.1);
        assert!(dstar_receive(&dstar_gmsk_demod(&hiss, 48000.0)).is_empty());
    }

    // Tests [@ANCHOR: ham_digital_modes:DStarGmskStream]
    // Tests [@ANCHOR: ham_digital_modes:dstar_gmsk_stream_new]
    // Tests [@ANCHOR: ham_digital_modes:dstar_gmsk_stream_push]
    // Tests [@ANCHOR: ham_digital_modes:dstar_gmsk_stream_finish]
    // Tests [@ANCHOR: ham_digital_modes:dstar_gmsk_stream_take]
    // Tests [@ANCHOR: ham_digital_modes:dstar_gmsk_stream_clock]
    #[test]
    fn audio_in_pieces_gives_the_same_bits_as_all_at_once() {
        let (sent, _) = transmission();
        for rate in [48000.0, 24000.0] {
            let audio = noisy(&dstar_gmsk_modulate(&sent, rate), 15.0, 0.3);
            let whole = dstar_gmsk_demod(&audio, rate);
            for size in [1, 37, 960, audio.len()] {
                let mut stream = DStarGmskStream::new(rate).unwrap();
                let mut got: Vec<bool> = audio.chunks(size).flat_map(|c| stream.push(c)).collect();
                got.extend(stream.finish());
                assert_eq!(got, whole, "{rate} Hz in pieces of {size}");
            }
        }
        assert!(DStarGmskStream::new(9000.0).is_none());
    }
}
