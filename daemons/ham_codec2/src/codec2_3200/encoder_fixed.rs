// SPDX-License-Identifier: LGPL-2.1-only
//! The real, forward-looking fixed-point encoder --
//! `docs/references/FIXED_POINT_ENCODER_IMPLEMENTATION_PUNCH_LIST.md`'s
//! own tracked build, one stage at a time, checked against
//! `floating_reference::Encoder` (the original, fully-`f32` pipeline,
//! kept live specifically to serve as that per-frame diff reference --
//! Bruce's own recorded product decision).
//!
//! **Current state (2026-09-20)**: the whole encode path is integer, with
//! no `f32`/`f64` at run time. Windowing, autocorrelation, Levinson-Durbin,
//! bandwidth expansion, line spectral pair search (`lpc::lpc_to_lsp_q23_
//! from_integer_ak`, integer root search over Q29 abscissae), the pitch
//! estimator (`nlp::nlp_fixed_bin`, returns a bin index; the transmitted
//! pitch index is a committed table lookup), the energy quantizer
//! (`quantise::encode_energy_q23`) and the line spectral pair quantizer
//! (`quantise::encode_lsps_delta_scalar_q23`) all take and return
//! integers. Every table is a committed constant in `tables.rs`. The
//! float versions of these boundaries still exist (other codec modes and
//! the reference comparisons use them); the test `encode_integer_
//! boundaries_agree_with_the_float_boundaries` measures how closely the
//! integer path reproduces them. A status comment can go stale: re-derive
//! this by reading `encode()` below.

use super::{bits, BYTES_PER_FRAME, E_BITS, M_PITCH, N_SAMP, SAMPLES_PER_FRAME, WO_BITS};
use super::{lpc, nlp, quantise, tables, voicing, window};

// [@ANCHOR: encoder_fixed_encoder_fixed_struct]
pub struct EncoderFixed {
    /// Raw sample history, `i16`-native. The whole encode path is integer:
    /// pitch, energy and line spectral pairs reach their quantizers as
    /// integers (pitch bin, Q23 energy, Q23 radians); no `f32` or `f64` is
    /// touched at run time, and every table is a committed constant in
    /// `tables.rs`.
    pub(super) sn: [i16; M_PITCH],
    pub(super) nlp_state: nlp::NlpStateFixed,
    voicing_state: voicing::VoicingStateFixed,
}

impl Default for EncoderFixed {
    fn default() -> Self {
        EncoderFixed {
            sn: [0; M_PITCH],
            nlp_state: nlp::NlpStateFixed::new(),
            voicing_state: voicing::VoicingStateFixed::new(),
        }
    }
}

impl EncoderFixed {
    pub fn new() -> Self {
        Self::default()
    }

    // [@ANCHOR: encoder_fixed:shift_in]
    pub(super) fn shift_in(&mut self, new_samples: &[i16]) {
        self.sn.copy_within(N_SAMP.., 0);
        self.sn[M_PITCH - N_SAMP..].copy_from_slice(new_samples);
    }

    /// Same real frame structure as `floating_reference::Encoder::
    /// encode` (see that function's own doc comment) -- this is the one
    /// place in the whole crate where migrated and not-yet-migrated
    /// stages sit side by side, so it doubles as the punch list's own
    /// real, checkable status: every `as f32` conversion below marks a
    /// stage still delegating to the float reference.
    // [@ANCHOR: EncoderFixed::encode]
    // (`packed` is only a named binding so the `codec2_profile` hook can run after packing.)
    #[allow(clippy::let_and_return)]
    pub fn encode(&mut self, speech: &[i16; SAMPLES_PER_FRAME]) -> [u8; BYTES_PER_FRAME] {
        profile_mark!(15);
        self.shift_in(&speech[..N_SAMP]);

        // nlp::nlp_fixed: migrated, real i16 in, no conversion at all.
        // (The pitch bin of this first half-frame is not needed; the call only advances the
        // estimator's own filter/decimation history, exactly as before.)
        let _ = nlp::nlp_fixed_bin(&mut self.nlp_state, &self.sn);
        profile_mark!(0);
        // voicing::is_voiced_fixed: migrated, real i16 in, no
        // conversion at all.
        let voiced0 =
            voicing::is_voiced_fixed(&mut self.voicing_state, &self.sn[M_PITCH - N_SAMP..]);
        profile_mark!(1);

        self.shift_in(&speech[N_SAMP..]);
        let f0_bin = nlp::nlp_fixed_bin(&mut self.nlp_state, &self.sn);
        profile_mark!(0);
        let voiced1 =
            voicing::is_voiced_fixed(&mut self.voicing_state, &self.sn[M_PITCH - N_SAMP..]);
        profile_mark!(1);

        // quantise::encode_wo takes the one f32 boundary value nlp_fixed
        // itself produces (its own final Hz->bin conversion) -- see
        // nlp.rs's own doc comment on why that's still the right
        // boundary point rather than pushing the quantizer itself into
        // fixed point.
        let wo_index = tables::NLP_BIN_WO_INDEX[f0_bin] as u32;
        profile_mark!(2);

        let (e_index, lsp_indexes) = self.lpc_fields();

        let fields = bits::FrameFields {
            voiced0,
            voiced1,
            wo_index,
            e_index,
            lsp_indexes,
        };
        let packed = bits::pack_frame(&fields, WO_BITS, E_BITS);
        profile_mark!(8);
        packed
    }

    /// The energy and line spectral pair indexes of the frame now in the history buffer: window,
    /// autocorrelate, Levinson-Durbin, bandwidth expansion, LSPs and their quantizers, integer
    /// end to end. Shared with `EncoderMbe`, which differs only in pitch and voicing.
    // [@ANCHOR: EncoderFixed::lpc_fields]
    pub(super) fn lpc_fields(&self) -> (u32, [u32; super::LPC_ORD]) {
        // Windowing + autocorrelate + Levinson-Durbin: MIGRATED, genuine
        // fixed-point, no f32 anywhere in this block. `wn_q[i] = sn[i] *
        // window_fixed[i]` is naturally Q30 (an integer sample times a
        // Q0.30 coefficient adds no extra fractional bits of its own);
        // `>> 7` brings it to Q8.23, autocorrelate_fixed's own expected
        // input format (see that function's own doc comment for the
        // real measured margin).
        //
        // Only the window's non-zero span is windowed and correlated (`window::ANALYSIS_SPAN`):
        // outside it every windowed sample is an exact zero, so this is bit-exact with the whole
        // buffer (`tests/integration/codec2_3200_encoder_golden_hash.rs` pins it) and skips about 13 percent of
        // the multiply-accumulates.
        let span = window::ANALYSIS_SPAN;
        let mut wn_q = [0i32; M_PITCH];
        for ((w, &s), &win) in wn_q[span.clone()]
            .iter_mut()
            .zip(self.sn[span.clone()].iter())
            .zip(tables::WINDOW_ANALYSIS_Q30[span.clone()].iter())
        {
            *w = ((s as i64 * win as i64) >> 7) as i32;
        }
        let r_q = lpc::autocorrelate_fixed(&wn_q[span]);
        profile_mark!(3);
        // White noise correction (fixed point) applies only to
        // Levinson-Durbin's own input -- a separate corrected copy, so
        // lpc_energy_fixed below still reports the real, uncorrected
        // signal energy (matching floating_reference::Encoder's own
        // r_for_levinson pattern).
        let mut r_q_for_levinson = r_q;
        lpc::apply_white_noise_correction_fixed(&mut r_q_for_levinson);
        let mut a_q23 = lpc::levinson_durbin_q23_from_integer_r(&r_q_for_levinson);
        profile_mark!(4);

        // Frame energy: the prediction error of the white-noise-corrected
        // model itself (the corrected predictor on the corrected
        // autocorrelation). The decoder rebuilds loudness from this energy
        // times the envelope of the transmitted line spectral pairs, which
        // come from the same corrected predictor, so the two must belong to
        // one model. Measured 2026-11-07 on the four Open Speech Repository
        // sentences (decoded frame loudness against the original): this
        // pairing is the closest of the three tried. The corrected predictor
        // on the uncorrected R (before) read 0.6 to 1.6 dB quiet on frames
        // with 20 to 30 dB of prediction gain; the uncorrected minimum error
        // (what the C reference sends, with its uncorrected envelope) read
        // 4.6 to 5.6 dB quiet there, because it does not belong to this
        // envelope. The correction itself is what keeps the recursion away
        // from the ill-conditioned frames (see `apply_white_noise_correction_fixed`).
        let e_q23 = lpc::lpc_energy_q23(&a_q23, &r_q_for_levinson);
        profile_mark!(5);

        // bw_gamma + lpc_to_lsp: now fixed-point too, including the
        // acos() call itself (lpc::acos_lut_fixed). lsp stays f32-typed
        // only because interp.rs/quantise.rs downstream aren't migrated
        // yet -- the established "integer core, float boundary"
        // pattern, now reached one stage later than before.
        lpc::apply_bw_gamma_fixed(&mut a_q23);
        let lsp_q23 =
            lpc::lpc_to_lsp_q23_from_integer_ak(&a_q23).unwrap_or(tables::MOD_FALLBACK_LSP_Q23);
        profile_mark!(6);

        // quantise::encode_energy already routes through fixed_point::
        // log2_lut (now genuinely integer, see that module). encode_
        // lsps_delta_scalar_fixed below is this stage's own fixed-point
        // sibling, verified to produce byte-identical transmitted
        // indices to the float version on the real captured LSP corpus
        // (quantise.rs's own test) -- no tolerance, exact agreement.

        let e_index = quantise::encode_energy_q23(e_q23);
        let lsp_indexes = quantise::encode_lsps_delta_scalar_q23(&lsp_q23);
        profile_mark!(7);

        (e_index, lsp_indexes)
    }
}

#[cfg(test)]
mod tests {
    // Tests [@ANCHOR: encoder_fixed_encoder_fixed_struct]
    use super::*;
    use crate::codec2_3200::floating_reference;
    use crate::codec2_3200::Decoder;

    fn synthetic_speech_frame(f0: f32, t0: usize) -> [i16; SAMPLES_PER_FRAME] {
        core::array::from_fn(|i| {
            let t = (t0 + i) as f32 / super::super::SAMPLE_RATE as f32;
            let v = 8000.0 * (std::f32::consts::TAU * f0 * t).sin()
                + 3000.0 * (std::f32::consts::TAU * 2.0 * f0 * t).sin();
            v as i16
        })
    }

    /// Direct unit test for `shift_in`'s own sliding-window contract
    /// (previously only exercised indirectly via `encode()`'s own
    /// round-trip tests): drops the OLDEST `new_samples.len()` samples
    /// and appends the new ones at the end, preserving everything in
    /// between untouched -- not an off-by-one shift in either direction.
    #[test]
    // Tests [@ANCHOR: encoder_fixed:shift_in]
    fn shift_in_drops_the_oldest_samples_and_appends_the_new_ones_at_the_end() {
        let mut encoder = EncoderFixed::new();
        // Seed a known, distinct value per index so any misalignment
        // (off-by-one, wrong direction, wrong slice length) shows up as
        // a mismatched value rather than coincidentally matching.
        for (i, s) in encoder.sn.iter_mut().enumerate() {
            *s = i as i16;
        }
        let new_samples: [i16; N_SAMP] = core::array::from_fn(|i| 1000 + i as i16);
        encoder.shift_in(&new_samples);

        // The first M_PITCH - N_SAMP samples are now what used to be at
        // indices [N_SAMP, M_PITCH) -- i.e. sn[i] == i + N_SAMP.
        for i in 0..(M_PITCH - N_SAMP) {
            assert_eq!(
                encoder.sn[i],
                (i + N_SAMP) as i16,
                "sn[{i}] should be the old sn[{}] (shifted left), got {}",
                i + N_SAMP,
                encoder.sn[i]
            );
        }
        // The last N_SAMP samples are exactly new_samples, in order.
        assert_eq!(&encoder.sn[M_PITCH - N_SAMP..], &new_samples[..]);
    }

    /// Not a claim of correctness -- `EncoderFixed` is still mostly the
    /// float pipeline under the hood (see this file's own doc comment).
    /// This is the same basic "produces finite, reasonably-scaled,
    /// non-degenerate audio and doesn't panic" sanity check
    /// `floating_reference`'s own round-trip test runs, kept passing
    /// here as each stage migrates so a regression is caught immediately
    /// rather than discovered later.
    #[test]
    // Tests [@ANCHOR: ham_codec2:codec2_3200_lpc_levinson_durbin_q23_from_integer_r]
    // Tests [@ANCHOR: EncoderFixed::encode]
    // Tests [@ANCHOR: levinson_durbin_fixed_from_integer_r]
    fn encode_decode_round_trip_produces_finite_reasonably_scaled_audio() {
        let mut encoder = EncoderFixed::new();
        let mut decoder = Decoder::new();
        let mut max_abs = 0i32;
        let mut sumsq = 0.0f64;
        let mut n_samples = 0u64;

        for frame_idx in 0..40 {
            let f0 = 120.0 + 40.0 * (frame_idx as f32 * 0.3).sin();
            let speech = synthetic_speech_frame(f0, frame_idx * SAMPLES_PER_FRAME);
            let bits = encoder.encode(&speech);
            let out = decoder.decode(&bits);
            for &s in &out {
                max_abs = max_abs.max(s.abs() as i32);
                sumsq += (s as f64) * (s as f64);
                n_samples += 1;
            }
        }

        let rms = (sumsq / n_samples as f64).sqrt();
        assert!(rms > 50.0, "decoded audio looks like silence, RMS={rms}");
        assert!(rms < 20000.0, "decoded audio implausibly loud, RMS={rms}");
        assert!(max_abs > 0, "decoded audio is all zero");
    }

    /// The real comparison the parallel-encoder architecture exists
    /// for: does `EncoderFixed`'s own bitstream, decoded, sound like
    /// `floating_reference::Encoder`'s does, on the identical real
    /// input? Not bit-exactness (a quantized 3200bps vocoder was never
    /// going to be that fragile a target, and `mod.rs`'s own doc comment
    /// already establishes encoders have real design freedom in how they
    /// arrive at a quantizer index) -- real, measured correlation between
    /// the two decoded waveforms, matching this crate's own established
    /// methodology for comparing two valid encoders/decoders of the same
    /// signal (see `codec2_3200::tests::decoder_matches_the_real_
    /// reference_decoder_on_a_real_captured_synthetic_signal_bitstream`'s
    /// own use of Pearson correlation for exactly this kind of
    /// comparison). This is the first point in `EncoderFixed`'s own
    /// build where such a comparison is meaningful at all -- before the
    /// windowing/autocorrelate/Levinson-Durbin migration, `EncoderFixed`
    /// and `floating_reference::Encoder` ran identical float code for
    /// everything but voicing, so a high correlation would have proven
    /// nothing.
    #[test]
    fn encoder_fixed_produces_highly_correlated_audio_with_the_float_reference_encoder() {
        let mut fixed_encoder = EncoderFixed::new();
        let mut float_encoder = floating_reference::Encoder::new();
        let mut fixed_decoder = Decoder::new();
        let mut float_decoder = Decoder::new();

        let mut fixed_pcm: Vec<i16> = Vec::new();
        let mut float_pcm: Vec<i16> = Vec::new();

        for frame_idx in 0..40 {
            let f0 = 120.0 + 40.0 * (frame_idx as f32 * 0.3).sin();
            let speech = synthetic_speech_frame(f0, frame_idx * SAMPLES_PER_FRAME);
            let fixed_bits = fixed_encoder.encode(&speech);
            let float_bits = float_encoder.encode(&speech);
            fixed_pcm.extend_from_slice(&fixed_decoder.decode(&fixed_bits));
            float_pcm.extend_from_slice(&float_decoder.decode(&float_bits));
        }

        let n = fixed_pcm.len();
        let mean_a: f64 = fixed_pcm.iter().map(|&s| s as f64).sum::<f64>() / n as f64;
        let mean_b: f64 = float_pcm.iter().map(|&s| s as f64).sum::<f64>() / n as f64;
        let mut cov = 0.0f64;
        let mut var_a = 0.0f64;
        let mut var_b = 0.0f64;
        for i in 0..n {
            let da = fixed_pcm[i] as f64 - mean_a;
            let db = float_pcm[i] as f64 - mean_b;
            cov += da * db;
            var_a += da * da;
            var_b += db * db;
        }
        let corr = cov / (var_a * var_b).sqrt();
        println!("EncoderFixed vs floating_reference::Encoder decoded-audio correlation: {corr}");
        assert!(
            corr > 0.99,
            "EncoderFixed's own bitstream diverged from floating_reference::Encoder's on identical input: correlation={corr} (expected > 0.99) -- since both now run the same windowing/autocorrelate/Levinson-Durbin chain (fixed-point vs float), a large drop here would mean a real bug in the fixed-point migration, not just an expected quantizer-index difference"
        );
    }

    impl EncoderFixed {
        /// The encoder as it was before its float boundaries were made
        /// integer: same integer core, but pitch, energy and line spectral
        /// pairs cross an `f32` on the way to the quantizers. Test oracle
        /// for `encode_integer_boundaries_agree_with_the_float_boundaries`.
        fn encode_with_float_boundaries(
            &mut self,
            speech: &[i16; SAMPLES_PER_FRAME],
        ) -> [u8; BYTES_PER_FRAME] {
            self.shift_in(&speech[..N_SAMP]);
            nlp::nlp_fixed(&mut self.nlp_state, &self.sn);
            let voiced0 =
                voicing::is_voiced_fixed(&mut self.voicing_state, &self.sn[M_PITCH - N_SAMP..]);
            self.shift_in(&speech[N_SAMP..]);
            let f0 = nlp::nlp_fixed(&mut self.nlp_state, &self.sn);
            let voiced1 =
                voicing::is_voiced_fixed(&mut self.voicing_state, &self.sn[M_PITCH - N_SAMP..]);
            let wo_index = quantise::encode_wo(nlp::f0_to_wo(f0));
            let mut wn_q = [0i32; M_PITCH];
            for ((w, &s), &win) in wn_q
                .iter_mut()
                .zip(self.sn.iter())
                .zip(tables::WINDOW_ANALYSIS_Q30.iter())
            {
                *w = ((s as i64 * win as i64) >> 7) as i32;
            }
            let r_q = lpc::autocorrelate_fixed(&wn_q);
            let mut r_q_for_levinson = r_q;
            lpc::apply_white_noise_correction_fixed(&mut r_q_for_levinson);
            let (_ak, mut a_q23) = lpc::levinson_durbin_fixed_from_integer_r(&r_q_for_levinson);
            let e = lpc::lpc_energy_fixed(&a_q23, &r_q_for_levinson);
            lpc::apply_bw_gamma_fixed(&mut a_q23);
            let lsp = lpc::lpc_to_lsp_from_integer_ak(&a_q23)
                .unwrap_or_else(crate::codec2_3200::fallback_lsp);
            let fields = bits::FrameFields {
                voiced0,
                voiced1,
                wo_index,
                e_index: quantise::encode_energy(e),
                lsp_indexes: quantise::encode_lsps_delta_scalar_fixed(&lsp),
            };
            bits::pack_frame(&fields, WO_BITS, E_BITS)
        }
    }

    fn read_wav(path: &str) -> Vec<i16> {
        let data = std::fs::read(path).unwrap_or_else(|e| panic!("{path}: {e}"));
        data[44..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| i16::from_le_bytes([b[0], b[1]]))
            .collect()
    }

    /// The integer pitch/energy/line-spectral-pair boundaries must give
    /// the same transmitted indices as the float boundaries they replaced,
    /// except within a rounding whisker of a quantizer decision boundary.
    /// Measured on the four real 8 kHz speech recordings under
    /// `tests/fixtures/osr_speech/`: pitch index is identical by
    /// construction (table of the float path); the energy and line
    /// spectral pair indices may differ only by one level and only in a
    /// tiny fraction of frames.
    #[test]
    // Tests [@ANCHOR: encode_energy_q23]
    // Tests [@ANCHOR: lpc_to_lsp_q23]
    // Tests [@ANCHOR: find_next_root_q29]
    // Tests [@ANCHOR: nlp_fixed_bin]
    fn encode_integer_boundaries_agree_with_the_float_boundaries() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/osr_speech");
        let mut frames = 0usize;
        let mut wo_diff = 0usize;
        let mut e_diff = 0usize;
        let mut lsp_frames_diff = 0usize;
        let mut lsp_fields_diff = 0usize;
        let mut max_step = 0i64;
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|e| e != "wav") {
                continue;
            }
            let samples = read_wav(path.to_str().unwrap());
            let mut prod = EncoderFixed::new();
            let mut oracle = EncoderFixed::new();
            for chunk in samples.as_chunks::<SAMPLES_PER_FRAME>().0 {
                let frame: [i16; SAMPLES_PER_FRAME] = *chunk;
                let a = bits::unpack_frame(&prod.encode(&frame), WO_BITS, E_BITS);
                let b = bits::unpack_frame(
                    &oracle.encode_with_float_boundaries(&frame),
                    WO_BITS,
                    E_BITS,
                );
                frames += 1;
                assert_eq!((a.voiced0, a.voiced1), (b.voiced0, b.voiced1));
                wo_diff += (a.wo_index != b.wo_index) as usize;
                e_diff += (a.e_index != b.e_index) as usize;
                if a.e_index != b.e_index {
                    max_step = max_step.max((a.e_index as i64 - b.e_index as i64).abs());
                }
                let d = a
                    .lsp_indexes
                    .iter()
                    .zip(b.lsp_indexes.iter())
                    .filter(|(x, y)| x != y)
                    .count();
                lsp_fields_diff += d;
                lsp_frames_diff += (d > 0) as usize;
                for (x, y) in a.lsp_indexes.iter().zip(b.lsp_indexes.iter()) {
                    max_step = max_step.max((*x as i64 - *y as i64).abs());
                }
            }
        }
        println!(
            "{frames} frames: wo differs {wo_diff}, energy differs {e_diff}, lsp differs in {lsp_frames_diff} frames ({lsp_fields_diff} fields), max index step {max_step}"
        );
        assert_eq!(
            wo_diff, 0,
            "pitch index is table-derived from the float path and must be identical"
        );
        assert!(
            max_step <= 1,
            "an integer boundary moved an index by more than one level"
        );
        // Measured on 2026-09-20 (see the println above); thresholds leave headroom
        // for the encoder's slow drift but would catch a real regression.
        assert!(
            e_diff * 2000 <= frames,
            "energy index disagreed in {e_diff}/{frames} frames"
        );
        assert!(
            lsp_frames_diff * 500 <= frames,
            "lsp index disagreed in {lsp_frames_diff}/{frames} frames"
        );
    }
}
