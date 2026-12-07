// SPDX-License-Identifier: AGPL-3.0-or-later
//! FT8 decode and encode, our own implementation on the shared FTx codec (`src/ftx`): 77-bit
//! message, CRC-14, LDPC(174,91), and the receive engine `ftx::rx` (docs/references/FT8_RX_SPEC.md).
//! WSJT-X and ft8_lib are test oracles only (tools/ft8_lib_oracle, tests/reference_decode.rs) and
//! are never built into or linked with this crate.
//!
//! FT8 is a slotted protocol (~15s transmit windows): `feed` accumulates audio; call `decode()`
//! once per slot boundary (the caller's job to track, same as any FT8 client), then `reset()`
//! before the next slot.
//!
//! `encode_message()` packs a message and returns its 79 channel tones. `synthesize_waveform()`
//! turns that tone sequence into transmittable audio: continuous-phase GFSK with the Gaussian pulse
//! (BT=2.0) and raised-cosine start/end ramp, per `docs/references/FT8_FT4_GFSK_WAVEFORM_SPEC.md`
//! (Franke/Somerville/Taylor, "The FT4 and FT8 Communication Protocols," QEX, July/August 2020).

use crate::ftx::hash::Hashes;
use crate::ftx::{ft4_rx, ft8_rx};

/// Channel symbols in one FT8 transmission.
pub const FT8_NN: usize = 79;

/// Resample to 12 kHz: integer multiples are low-pass filtered (windowed sinc, 4.5 kHz cutoff)
/// and decimated; other rates use linear interpolation.
// [@ANCHOR: ft8_to_12k]
fn to_12k(x: &[f32], rate: u32) -> Vec<f32> {
    if rate == 12_000 {
        return x.to_vec();
    }
    if rate.is_multiple_of(12_000) {
        let f = (rate / 12_000) as usize;
        let half = 4 * f;
        let fc = 4500.0 / rate as f64;
        let h: Vec<f64> = (0..=2 * half)
            .map(|i| {
                let n = i as f64 - half as f64;
                let sinc = if n == 0.0 {
                    2.0 * fc
                } else {
                    (2.0 * std::f64::consts::PI * fc * n).sin() / (std::f64::consts::PI * n)
                };
                let w = 0.5 - 0.5 * (std::f64::consts::PI * i as f64 / half as f64).cos();
                sinc * w
            })
            .collect();
        let gain: f64 = h.iter().sum();
        return (0..x.len() / f)
            .map(|o| {
                let c = o * f;
                let mut s = 0.0;
                for (i, hv) in h.iter().enumerate() {
                    let j = c as i64 + i as i64 - half as i64;
                    if j >= 0 && (j as usize) < x.len() {
                        s += hv * x[j as usize] as f64;
                    }
                }
                (s / gain) as f32
            })
            .collect();
    }
    let ratio = rate as f64 / 12_000.0;
    (0..(x.len() as f64 / ratio) as usize)
        .map(|o| {
            let p = o as f64 * ratio;
            let i = p as usize;
            let fr = (p - i as f64) as f32;
            x[i] * (1.0 - fr) + x[(i + 1).min(x.len() - 1)] * fr
        })
        .collect()
}

// [@ANCHOR: ft8_ft8_decoder_struct]
pub struct Ft8Decoder {
    rate: u32,
    f_min: f32,
    f_max: f32,
    audio: Vec<f32>,
    /// FT4 (7.5 s slots) rather than FT8.
    ft4: bool,
    /// Calls seen so far, kept across slots to resolve hashed calls.
    hashes: Hashes,
}

impl Ft8Decoder {
    /// `sample_rate` is the input audio rate (12000 Hz is FT8's own; integer multiples such as 48000
    /// are decimated). `f_min`/`f_max` bound the audio frequency of a signal's lowest tone in Hz;
    /// 200.0/3000.0 matches WSJT-X's default FT8 analysis window.
    // [@ANCHOR: Ft8Decoder::new]
    pub fn new(sample_rate: u32, f_min: f32, f_max: f32) -> Option<Self> {
        let nyquist = sample_rate as f32 / 2.0;
        if sample_rate == 0
            || !(f_min.is_finite() && f_max.is_finite())
            || f_min < 0.0
            || f_max <= f_min
            || f_max > nyquist
        {
            return None;
        }
        Some(Ft8Decoder {
            rate: sample_rate,
            f_min,
            f_max,
            audio: Vec::new(),
            ft4: false,
            hashes: Hashes::default(),
        })
    }

    /// A decoder for FT4: same arguments as `new`, fed one 7.5 s slot at a time.
    // [@ANCHOR: Ft8Decoder::new_ft4]
    pub fn new_ft4(sample_rate: u32, f_min: f32, f_max: f32) -> Option<Self> {
        let mut d = Self::new(sample_rate, f_min, f_max)?;
        d.ft4 = true;
        Some(d)
    }

    /// Accumulates audio samples; call `decode()` at the end of a ~15s FT8 slot.
    // [@ANCHOR: Ft8Decoder::feed]
    pub fn feed(&mut self, samples: &[f32]) {
        self.audio.extend_from_slice(samples);
    }

    /// Decodes every signal in the audio accumulated so far. Returns (message_text, snr_estimate
    /// in 2500 Hz dB, freq_hz of the lowest tone). Does not clear the audio -- call `reset()` before
    /// the next slot's audio.
    // [@ANCHOR: Ft8Decoder::decode]
    pub fn decode(&mut self) -> Vec<(String, i32, f32)> {
        self.decode_timed()
            .into_iter()
            .map(|(text, snr, freq, _)| (text, snr, freq))
            .collect()
    }

    /// Like `decode()`, with a fourth value: the signal's start in seconds from the first
    /// sample fed since the last `reset()` (can be slightly negative). Feed audio from the
    /// FT8 slot boundary and the DT as WSJT-X reports it is this value minus 0.5 s.
    // [@ANCHOR: Ft8Decoder::decode_timed]
    pub fn decode_timed(&mut self) -> Vec<(String, i32, f32, f32)> {
        let x = to_12k(&self.audio, self.rate);
        let (f_lo, f_hi) = (self.f_min as f64, self.f_max as f64);
        let found: Vec<(String, f64, f64, f64)> = if self.ft4 {
            ft4_rx::decode_with(&x, f_lo, f_hi, &mut self.hashes)
                .into_iter()
                .map(|d| (d.text, d.freq, d.dt, d.snr_db))
                .collect()
        } else {
            ft8_rx::decode_with(&x, f_lo, f_hi, &mut self.hashes)
                .into_iter()
                .map(|d| (d.text, d.freq, d.dt, d.snr_db))
                .collect()
        };
        found
            .into_iter()
            .map(|(text, freq, dt, snr)| (text, snr.round() as i32, freq as f32, (dt + 0.5) as f32))
            .collect()
    }

    /// Clears the accumulated audio for the next FT8 slot (the calls seen so far are kept).
    pub fn reset(&mut self) {
        self.audio.clear();
    }
}

/// Packs `text` into an FT8 message and generates its 79-symbol tone sequence (each element a tone
/// index 0..7). Returns `None` if `text` can't be packed as a valid FT8 message. Does not produce
/// audio; pass the result to `synthesize_waveform()` for that.
// [@ANCHOR: encode_message]
pub fn encode_message(text: &str) -> Option<[u8; FT8_NN]> {
    crate::ftx::ft8_tones(text)
}

/// FT8 symbol/signaling interval, seconds -- docs/references/
/// FT8_FT4_GFSK_WAVEFORM_SPEC.md, Table 4.
const FT8_SYMBOL_PERIOD_S: f64 = 0.160;
/// GFSK smoothing filter's bandwidth-time product for FT8 (BT=2.0;
/// FT4 uses BT=1.0, not implemented here). Same source, Table 4.
const FT8_BT: f64 = 2.0;
/// Modulation index h -- same source, Table 4. FT8 and FT4 both use 1.
const FT8_MODULATION_INDEX: f64 = 1.0;

/// The GFSK Gaussian-smoothed frequency-deviation pulse shape, normalized
/// to unit area. `t` and the returned deviation are both in units of the
/// symbol period (i.e. call with `t / FT8_SYMBOL_PERIOD_S`, and the
/// result already has the `1/(2T)` normalization baked in via the
/// `symbol_period_s` parameter). Equation 3 in
/// docs/references/FT8_FT4_GFSK_WAVEFORM_SPEC.md:
///   p(t) = (1/2T) * [erf(kBT(t/T + 0.5)) - erf(kBT(t/T - 0.5))]
/// with k = pi*sqrt(2/ln2).
// [@ANCHOR: gfsk_pulse]
fn gfsk_pulse(t_over_symbol_period: f64, symbol_period_s: f64) -> f64 {
    // k = pi * sqrt(2 / ln 2) = 5.336... (matches the paper's own stated
    // value exactly -- computed directly, not a hardcoded literal, so it
    // can't silently drift from a transcription error).
    let k = std::f64::consts::PI * (2.0 / std::f64::consts::LN_2).sqrt();
    let kbt = k * FT8_BT;
    let a = libm::erf(kbt * (t_over_symbol_period + 0.5));
    let b = libm::erf(kbt * (t_over_symbol_period - 0.5));
    (a - b) / (2.0 * symbol_period_s)
}

/// Synthesizes a real, transmittable FT8 audio waveform from a 79-symbol
/// tone sequence (as produced by `encode_message()`), at `sample_rate`
/// Hz, with the FT8 tone-space carrier centered at `base_freq_hz`
/// (WSJT-X's own convention places the lowest tone near the low edge of
/// the audio passband, commonly ~1000-1500 Hz -- the caller picks the
/// actual dial-frequency offset). Returns real f32 PCM samples, roughly
/// 79 * 0.160s = 12.64s worth (plus the ramp, negligible).
///
/// Implements docs/references/FT8_FT4_GFSK_WAVEFORM_SPEC.md directly:
/// continuous-phase FSK (`s(t) = A*cos(2*pi*f_c*t + phi(t))`), frequency
/// deviation as the superposition of one Gaussian-smoothed pulse per
/// symbol (`f_d(t) = h * sum(b_n * p(t - nT))`), phase as the running
/// integral of that deviation, and a raised-cosine amplitude ramp over
/// the first/last T/8 = 20ms so the signal doesn't key on/off with a
/// hard edge.
///
/// `None` unless `sample_rate` is within `WAVEFORM_RATE_RANGE` (the output is
/// allocated in proportion to it).
pub fn synthesize_waveform(
    tones: &[u8; FT8_NN],
    sample_rate: u32,
    base_freq_hz: f32,
) -> Option<Vec<f32>> {
    if !WAVEFORM_RATE_RANGE.contains(&sample_rate) {
        return None;
    }
    Some(synthesize_waveform_with_pulse(
        tones,
        sample_rate,
        base_freq_hz,
        gfsk_pulse,
    ))
}

/// Audio sample rates (Hz) `synthesize_waveform` accepts.
pub const WAVEFORM_RATE_RANGE: std::ops::RangeInclusive<u32> = 8_000..=200_000;

/// `synthesize_waveform()`'s actual implementation, parameterized on the
/// pulse-shape function -- factored out so a test can swap in an
/// unfiltered rectangular pulse for a real spectral-purity comparison
/// against the production `gfsk_pulse`, without duplicating the phase
/// integration/ramp logic.
// [@ANCHOR: synthesize_waveform_with_pulse]
fn synthesize_waveform_with_pulse(
    tones: &[u8; FT8_NN],
    sample_rate: u32,
    base_freq_hz: f32,
    pulse: impl Fn(f64, f64) -> f64,
) -> Vec<f32> {
    let dt = 1.0 / sample_rate as f64;
    polar_with_pulse(tones, sample_rate, pulse)
        .into_iter()
        .enumerate()
        .map(|(i, (amplitude, phase))| {
            let carrier_phase =
                2.0 * std::f64::consts::PI * base_freq_hz as f64 * (i as f64 * dt) + phase;
            (amplitude * carrier_phase.cos()) as f32
        })
        .collect()
}

/// The FT8 signal at 12 kHz as complex baseband (tone 0 at 0 Hz, unit amplitude), one sample per
/// 12 kHz tick from the start of symbol 0: `amp * exp(j * phi(t))`, the same modulation as
/// `synthesize_waveform` without its carrier. Used to subtract a decoded signal from a slot.
// [@ANCHOR: ft8_synthesize_baseband]
pub(crate) fn synthesize_baseband(tones: &[u8; FT8_NN]) -> Vec<(f32, f32)> {
    polar_with_pulse(tones, 12_000, gfsk_pulse)
        .into_iter()
        .map(|(a, ph)| ((a * ph.cos()) as f32, (a * ph.sin()) as f32))
        .collect()
}

/// Per sample (amplitude, modulation phase without the carrier) of the FT8 GFSK signal.
// [@ANCHOR: ft8_polar_with_pulse]
fn polar_with_pulse(
    tones: &[u8; FT8_NN],
    sample_rate: u32,
    pulse: impl Fn(f64, f64) -> f64,
) -> Vec<(f64, f64)> {
    let t_sym = FT8_SYMBOL_PERIOD_S;
    let n_symbols = FT8_NN;
    let total_duration_s = n_symbols as f64 * t_sym;
    let n_samples = (total_duration_s * sample_rate as f64).round() as usize;
    let dt = 1.0 / sample_rate as f64;
    let ramp_duration_s = t_sym / 8.0; // 20ms for FT8

    let mut samples = Vec::with_capacity(n_samples);
    let mut phase = 0.0f64; // running integral of 2*pi*f_d(t), i.e. phi(t)

    for i in 0..n_samples {
        let t = i as f64 * dt;

        // f_d(t) = h * sum_n( b_n * p(t - n*T) ), summed only over the
        // symbols whose pulse actually reaches this sample -- the paper's
        // own note that only the nearest symbol and its immediate
        // neighbors contribute meaningfully (a 3-symbol-wide window).
        let center_symbol = (t / t_sym).floor() as i64;
        let mut f_d = 0.0f64;
        for n in (center_symbol - 1)..=(center_symbol + 1) {
            if n < 0 || n as usize >= n_symbols {
                continue;
            }
            // Symbol n occupies [nT, (n+1)T], so its pulse is centred at (n + 0.5) T (as in
            // ft8_lib and WSJT-X); centring it at nT sent the whole signal half a symbol early.
            let symbol_center_t = (n as f64 + 0.5) * t_sym;
            let t_over_period = (t - symbol_center_t) / t_sym;
            // The pulse's own support is effectively [-1.5T, 1.5T];
            // outside that erf(x)-erf(x) is numerically ~0 anyway, but
            // skip the libm calls for symbols clearly out of range.
            if t_over_period.abs() > 1.5 {
                continue;
            }
            let b_n = tones[n as usize] as f64;
            f_d += b_n * pulse(t_over_period, t_sym);
        }
        f_d *= FT8_MODULATION_INDEX;

        // phi(t) = 2*pi * integral_0^t f_d(tau) d(tau) -- rectangular
        // integration; dt is ~1/48000s, tiny relative to the pulse's own
        // timescale (T=0.16s), so accumulated error is negligible.
        phase += 2.0 * std::f64::consts::PI * f_d * dt;

        // Raised-cosine amplitude ramp: 0->1 over the first 20ms,
        // constant 1 in the middle, 1->0 over the last 20ms. Equation
        // A(t) = 0.5*(1 - cos(8*pi*t/T)), 0 <= t <= T/8, applied at both
        // ends (time-reversed at the end).
        let time_from_end = total_duration_s - t;
        let amplitude = if t < ramp_duration_s {
            0.5 * (1.0 - (8.0 * std::f64::consts::PI * t / t_sym).cos())
        } else if time_from_end < ramp_duration_s {
            0.5 * (1.0 - (8.0 * std::f64::consts::PI * time_from_end / t_sym).cos())
        } else {
            1.0
        };

        samples.push((amplitude, phase));
    }

    samples
}

#[cfg(test)]
mod tests {

    /// [@ANCHOR: synthesize_waveform] rejects a sample rate that would size the output without bound.
    #[test]
    fn waveform_synthesis_rejects_out_of_range_sample_rates() {
        let tones = encode_message("CQ K1ABC FN42").unwrap();
        for rate in [0, 1, 7_999, 200_001, u32::MAX] {
            assert!(
                synthesize_waveform(&tones, rate, 1500.0).is_none(),
                "rate {rate}"
            );
        }
        assert!(synthesize_waveform(&tones, 12_000, 1500.0).is_some());
    }
    // Tests [@ANCHOR: ft8_ft8_decoder_struct]
    // Tests [@ANCHOR: ft8_to_12k]
    use super::*;

    #[test]
    fn new_and_drop_do_not_crash() {
        let decoder = Ft8Decoder::new(12000, 200.0, 3000.0);
        assert!(decoder.is_some());
    }

    // Tests [@ANCHOR: Ft8Decoder::decode_timed]
    #[test]
    fn decode_timed_reports_the_signal_start_with_the_right_sign() {
        let tones = encode_message("K1ABC W9XYZ EN37").unwrap();
        let wave = synthesize_waveform(&tones, 12000, 1500.0).unwrap();
        for lead_s in [0.3f32, 0.8] {
            let mut samples = vec![0.0f32; (lead_s * 12000.0) as usize];
            samples.extend_from_slice(&wave);
            samples.resize(15 * 12000, 0.0);
            let mut decoder = Ft8Decoder::new(12000, 200.0, 3000.0).unwrap();
            decoder.feed(&samples);
            let decoded = decoder.decode_timed();
            let (_, _, _, t) = decoded
                .iter()
                .find(|d| d.0.contains("K1ABC"))
                .unwrap_or_else(|| panic!("no decode at lead {lead_s}: {decoded:?}"));
            assert!(
                (t - lead_s).abs() < 0.1,
                "start {t} s should be near the real {lead_s} s"
            );
        }
    }

    #[test]
    // Tests [@ANCHOR: Ft8Decoder::new]
    fn new_rejects_a_zero_sample_rate_instead_of_returning_a_decoder_that_would_hang() {
        // Bug found and fixed by this pass: sample_rate: 0 used to
        // produce a live, non-NULL session (the shim never validates
        // the argument) whose real block_size was 0 -- feed()'s own
        // `while pending.len() - offset >= self.block_size` loop can
        // never terminate against a 0 divisor-equivalent, since the
        // right-hand side is always 0. That's a real, reachable
        // infinite loop from ordinary API misuse (not exotic malformed
        // audio), not merely a theoretical concern. Confirm the fix by
        // checking construction itself now fails cleanly -- deliberately
        // not calling feed() on a sample_rate: 0 decoder even to prove
        // the old behavior, since that call would legitimately hang this
        // test process forever if the fix ever regressed.
        assert!(
            Ft8Decoder::new(0, 200.0, 3000.0).is_none(),
            "a zero sample rate must fail construction, not hand back a decoder whose feed() can never make progress"
        );
    }

    #[test]
    fn a_bad_frequency_range_fails_construction() {
        // Construction only: on the unfixed code these returned a live
        // decoder whose feed()/decode() hung or crashed.
        for (rate, lo, hi) in [
            (11678u32, -31949882.0f32, -2e-10f32),
            (12000, -1.0, 3000.0),
            (12000, 3000.0, 200.0),
            (12000, 200.0, 200.0),
            (12000, 200.0, 7000.0),
            (12000, f32::NAN, 3000.0),
            (12000, 200.0, f32::INFINITY),
        ] {
            assert!(
                Ft8Decoder::new(rate, lo, hi).is_none(),
                "range {lo}..{hi} at {rate} Hz must fail construction"
            );
        }
        assert!(Ft8Decoder::new(12000, 200.0, 3000.0).is_some());
    }

    #[test]
    fn decoding_silence_yields_no_messages() {
        let mut decoder = Ft8Decoder::new(12000, 200.0, 3000.0).unwrap();
        // Feed a full ~15s slot of silence -- 12000 Hz * 15s.
        decoder.feed(&vec![0.0f32; 12000 * 15]);
        let messages = decoder.decode();
        assert!(
            messages.is_empty(),
            "silence must never produce a phantom decode"
        );
    }

    /// The real correctness proof for synthesize_waveform(): if the GFSK
    /// pulse shape, symbol timing, or phase integration were wrong, this
    /// decoder (already reference-verified against the real jt9 decoder
    /// in tests/reference_decode.rs) would not lock onto the Costas sync
    /// pattern and would not recover the original message -- a much
    /// stronger check than "the math matches the paper's equations on
    /// paper," which this test makes unnecessary to trust blindly.
    #[test]
    // Tests [@ANCHOR: Ft8Decoder::new]
    // Tests [@ANCHOR: Ft8Decoder::feed]
    // Tests [@ANCHOR: Ft8Decoder::decode]
    // Tests [@ANCHOR: encode_message]
    fn synthesized_waveform_round_trips_through_the_real_decoder_at_12khz() {
        let message = "K1ABC W9XYZ EN37";
        let tones = encode_message(message).expect("a valid standard-format message must encode");

        let samples = synthesize_waveform(&tones, 12000, 1500.0).unwrap();
        // 79 symbols * 0.160s = 12.64s, at 12000 Hz.
        assert_eq!(samples.len(), (79.0_f64 * 0.160 * 12000.0).round() as usize);
        assert!(
            samples.iter().any(|&s| s.abs() > 0.01),
            "synthesized waveform must not be silence"
        );
        assert!(
            samples.iter().all(|&s| s.abs() <= 1.0 + 1e-6),
            "constant-envelope signal must never exceed unit amplitude"
        );

        let mut decoder = Ft8Decoder::new(12000, 200.0, 3000.0).unwrap();
        decoder.feed(&samples);
        let decoded = decoder.decode();
        assert!(
            decoded.iter().any(|(text, _, _)| text.contains("K1ABC") && text.contains("W9XYZ")),
            "expected to decode '{message}' back out of its own synthesized waveform, got {decoded:?}"
        );
    }

    /// Same round trip at 48kHz (hams_local_relay's own mic/speaker
    /// rate, not FT8's conventional 12kHz) -- confirms synthesis, not
    /// just decode, is correct at this daemon's real operating rate.
    #[test]
    fn synthesized_waveform_round_trips_through_the_real_decoder_at_48khz() {
        let message = "CQ K6BP CM87";
        let tones = encode_message(message).expect("a valid standard-format message must encode");

        let samples = synthesize_waveform(&tones, 48000, 1500.0).unwrap();
        let mut decoder = Ft8Decoder::new(48000, 200.0, 3000.0).unwrap();
        decoder.feed(&samples);
        let decoded = decoder.decode();
        assert!(
            decoded.iter().any(|(text, _, _)| text.contains("K6BP") && text.contains("CM87")),
            "expected to decode '{message}' back out of its own synthesized waveform at 48kHz, got {decoded:?}"
        );
    }

    /// `AUTO_TUNE_AND_MODE_DETECTION.md`'s real per-decode frequency:
    /// synthesize a known message at a known `base_freq_hz`, decode it,
    /// and confirm `decode()`'s own reported `freq_hz` tracks the real
    /// injected frequency -- the same real assertion `wspr_sync.rs`'s own
    /// `sync_search_and_decode_recovers_the_exact_message_on_a_clean_
    /// signal` test makes for `base_hz`, at FT8's own real tolerance
    /// (WSPR's 1Hz tolerance doesn't transfer: FT8's candidate search
    /// resolves frequency to one "fine bin",
    /// `1/(symbol_period*freq_osr)` = 1/(0.160*2) = 3.125Hz at this
    /// decoder's freq_osr=2, not WSPR's much finer per-symbol STFT).
    #[test]
    fn decode_reports_the_real_injected_frequency_at_12khz() {
        let message = "K1ABC W9XYZ EN37";
        let tones = encode_message(message).expect("a valid standard-format message must encode");
        let base_freq_hz = 1500.0f32;

        let samples = synthesize_waveform(&tones, 12000, base_freq_hz).unwrap();
        let mut decoder = Ft8Decoder::new(12000, 200.0, 3000.0).unwrap();
        decoder.feed(&samples);
        let decoded = decoder.decode();
        let (_, _, freq_hz) = decoded
            .iter()
            .find(|(text, _, _)| text.contains("K1ABC") && text.contains("W9XYZ"))
            .unwrap_or_else(|| panic!("expected to decode '{message}' back out of its own synthesized waveform, got {decoded:?}"));
        assert!(
            (freq_hz - base_freq_hz).abs() < 3.2,
            "reported freq_hz {freq_hz} should be within one fine bin (~3.125Hz) of the real injected {base_freq_hz}"
        );
    }

    /// Same real frequency-tracking proof at 48kHz (this daemon's real
    /// operating rate, not FT8's conventional 12kHz), and at a different
    /// base frequency than the 12kHz test above, so this isn't just
    /// re-proving the same one number.
    #[test]
    fn decode_reports_the_real_injected_frequency_at_48khz() {
        let message = "CQ K6BP CM87";
        let tones = encode_message(message).expect("a valid standard-format message must encode");
        let base_freq_hz = 2200.0f32;

        let samples = synthesize_waveform(&tones, 48000, base_freq_hz).unwrap();
        let mut decoder = Ft8Decoder::new(48000, 200.0, 3000.0).unwrap();
        decoder.feed(&samples);
        let decoded = decoder.decode();
        let (_, _, freq_hz) = decoded
            .iter()
            .find(|(text, _, _)| text.contains("K6BP") && text.contains("CM87"))
            .unwrap_or_else(|| panic!("expected to decode '{message}' back out of its own synthesized waveform at 48kHz, got {decoded:?}"));
        assert!(
            (freq_hz - base_freq_hz).abs() < 3.2,
            "reported freq_hz {freq_hz} should be within one fine bin (~3.125Hz) of the real injected {base_freq_hz}"
        );
    }

    /// The amplitude ramp is the one part of the spec that ISN'T tested
    /// by the round trip above (the decoder doesn't care about clean
    /// keying edges) -- verify it directly against the paper's own
    /// equation: A(0)=0, A(T/8)=1 (ramp-up complete), and the signal
    /// envelope actually starts near zero rather than jumping to full
    /// amplitude instantly.
    #[test]
    fn synthesis_ramps_up_smoothly_instead_of_keying_on_instantly() {
        let tones = encode_message("K1ABC W9XYZ EN37").unwrap();
        let sample_rate = 12000u32;
        let samples = synthesize_waveform(&tones, sample_rate, 1500.0).unwrap();

        // First sample (t=0): A(t) = 0.5*(1-cos(0)) = 0.
        assert!(
            samples[0].abs() < 1e-6,
            "signal must start at exactly zero amplitude, got {}",
            samples[0]
        );

        // A few samples in (still well inside the 20ms ramp), amplitude
        // should be small but the carrier is already oscillating -- not
        // a hard step to full scale.
        let one_ms_in = sample_rate as usize / 1000;
        assert!(
            samples[one_ms_in].abs() < 0.5,
            "amplitude 1ms into a 20ms ramp should still be well under full scale, got {}",
            samples[one_ms_in]
        );

        // Well past the 20ms ramp (at symbol 2, comfortably inside
        // steady-state), the envelope should be reaching full scale
        // somewhere in a local neighborhood (checked via max, since cos()
        // itself passes through zero regardless of envelope).
        let mid_start = (2.5 * 0.160 * sample_rate as f64) as usize;
        let mid_window = &samples[mid_start..mid_start + sample_rate as usize / 10];
        let mid_peak = mid_window.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
        assert!(
            mid_peak > 0.9,
            "steady-state envelope should reach near-unit amplitude, got peak {mid_peak}"
        );
    }

    /// An unfiltered rectangular pulse (unit height over one symbol
    /// period, normalized to unit area) -- the "no shaping at all"
    /// baseline this test compares the real `gfsk_pulse` against. Not a
    /// stand-in for FT4's BT=1.0 or any other real mode; just the
    /// theoretical worst case for spectral confinement.
    fn rectangular_pulse(t_over_symbol_period: f64, symbol_period_s: f64) -> f64 {
        if t_over_symbol_period.abs() <= 0.5 {
            1.0 / symbol_period_s
        } else {
            0.0
        }
    }

    /// Power of `samples` at `freq_hz`, via a direct discrete-time
    /// Fourier transform (Goertzel-equivalent single-bin DFT) -- exact
    /// for an arbitrary probe frequency, unlike an FFT which would need
    /// the probe frequency to land on a bin boundary, and needs no new
    /// dependency for a handful of single-frequency probes.
    fn power_at_freq(samples: &[f32], sample_rate: u32, freq_hz: f64) -> f64 {
        let dt = 1.0 / sample_rate as f64;
        let (mut re, mut im) = (0.0f64, 0.0f64);
        for (i, &s) in samples.iter().enumerate() {
            let angle = -2.0 * std::f64::consts::PI * freq_hz * (i as f64 * dt);
            re += s as f64 * angle.cos();
            im += s as f64 * angle.sin();
        }
        re * re + im * im
    }

    fn db(power: f64) -> f64 {
        10.0 * power.max(1e-300).log10()
    }

    /// This is the test the spec-sourcing work was actually for: BT=2.0
    /// Gaussian pulse shaping matters because it confines the transmitted
    /// signal's spectrum, and the round-trip decode tests above can't
    /// tell BT=2.0 apart from a wrong constant (or no filtering at all)
    /// -- the decoder is tolerant of exactly the kind of spectral
    /// splatter a wrong BT would cause. This test measures it directly:
    /// synthesize the same message with the real `gfsk_pulse` and with
    /// an unfiltered `rectangular_pulse`, and confirm the real pulse
    /// suppresses energy beyond the 8-tone band meaningfully more than
    /// the unfiltered baseline does, at several offsets past the band
    /// edge. A future edit that silently widens FT8_BT toward a
    /// rectangular pulse (or breaks the erf formula into something with
    /// no real filtering effect) fails this, where the round-trip tests
    /// would not.
    #[test]
    // Tests [@ANCHOR: synthesize_waveform_with_pulse]
    fn each_symbol_is_centred_in_its_own_160ms_slot() {
        // Demodulate to baseband and measure the mean frequency over the middle of each symbol;
        // it must equal that symbol's tone (a half-symbol shift would show the neighbour's).
        let tones = encode_message("K1ABC W9XYZ EN37").unwrap();
        let sr = 12000usize;
        let f_base = 1500.0f64;
        let f0 = f_base + 3.5 / FT8_SYMBOL_PERIOD_S; // mid-band, so every tone is within +-25 Hz
        let wave = synthesize_waveform(&tones, sr as u32, f_base as f32).unwrap();
        let spsym = (FT8_SYMBOL_PERIOD_S * sr as f64) as usize; // 1920
        let w = 240; // 20 ms boxcar, a whole number of 3 kHz cycles
        let (mut i_s, mut q_s) = (vec![0.0f64; wave.len()], vec![0.0f64; wave.len()]);
        for (k, &x) in wave.iter().enumerate() {
            let a = 2.0 * std::f64::consts::PI * f0 * k as f64 / sr as f64;
            i_s[k] = x as f64 * a.cos();
            q_s[k] = -(x as f64) * a.sin();
        }
        let avg = |v: &Vec<f64>, c: usize| v[c - w / 2..c + w / 2].iter().sum::<f64>();
        let phase_at = |c: usize| avg(&q_s, c).atan2(avg(&i_s, c));
        for n in [1usize, 3, 10, 20, 40, 60, 77] {
            let mid = n * spsym + spsym / 2;
            let (a, b) = (mid - spsym / 16, mid + spsym / 16);
            let mut d = phase_at(b) - phase_at(a);
            while d < -std::f64::consts::PI {
                d += 2.0 * std::f64::consts::PI;
            }
            while d > std::f64::consts::PI {
                d -= 2.0 * std::f64::consts::PI;
            }
            let hz = d / (2.0 * std::f64::consts::PI) / ((b - a) as f64 / sr as f64);
            let want = (tones[n] as f64 - 3.5) / FT8_SYMBOL_PERIOD_S;
            assert!(
                (hz - want).abs() < 2.0,
                "symbol {n}: {hz} Hz vs tone {want} Hz"
            );
        }
    }

    #[test]
    // Tests [@ANCHOR: gfsk_pulse]
    // Tests [@ANCHOR: synthesize_waveform_with_pulse]
    fn gfsk_pulse_shaping_suppresses_out_of_band_energy_more_than_an_unfiltered_pulse() {
        let tones = encode_message("K1ABC W9XYZ EN37").unwrap();
        let sample_rate = 12000u32;
        let base_freq_hz = 1500.0f32;
        let tone_spacing_hz = 1.0 / FT8_SYMBOL_PERIOD_S; // 6.25 Hz
        let band_low = base_freq_hz as f64;
        let band_high = base_freq_hz as f64 + 7.0 * tone_spacing_hz;
        let in_band_probe = (band_low + band_high) / 2.0;

        let gfsk = synthesize_waveform_with_pulse(&tones, sample_rate, base_freq_hz, gfsk_pulse);
        let rect =
            synthesize_waveform_with_pulse(&tones, sample_rate, base_freq_hz, rectangular_pulse);

        let gfsk_in_band_db = db(power_at_freq(&gfsk, sample_rate, in_band_probe));
        let rect_in_band_db = db(power_at_freq(&rect, sample_rate, in_band_probe));

        for offset_hz in [50.0, 100.0, 200.0] {
            let probe = band_low - offset_hz;
            let gfsk_suppression_db =
                gfsk_in_band_db - db(power_at_freq(&gfsk, sample_rate, probe));
            let rect_suppression_db =
                rect_in_band_db - db(power_at_freq(&rect, sample_rate, probe));
            assert!(
                gfsk_suppression_db > rect_suppression_db + 10.0,
                "at {offset_hz}Hz below the band edge, real GFSK shaping (BT={FT8_BT}) should suppress \
                 out-of-band energy at least 10dB more than an unfiltered rectangular pulse -- that's the \
                 entire reason FT8 uses Gaussian pulse shaping instead of raw FSK; got GFSK suppression \
                 {gfsk_suppression_db:.1}dB vs rectangular {rect_suppression_db:.1}dB"
            );
        }
    }
}
