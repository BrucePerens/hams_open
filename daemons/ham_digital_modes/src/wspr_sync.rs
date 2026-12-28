// Copyright © Bruce Perens K6BP.
// SPDX-License-Identifier: AGPL-3.0-or-later
#![allow(dead_code)]

//! WSPR sync search + tone detection: finds a real WSPR transmission's
//! actual frequency and time offset inside a raw audio capture, then
//! extracts the per-symbol soft evidence `wspr_decode.rs`'s sequential
//! decoder needs -- step 3 of `docs/proposals/
//! WSPR_DECODE_IMPLEMENTATION_PLAN.md`'s build order. Uses `weakmon`'s
//! `wspr.py` (MIT-licensed) purely as an algorithmic reference -- same
//! "read the protocol facts and reimplement" discipline `wspr.rs`'s own
//! encoder and `wspr_decode.rs`'s own decoder doc comments already
//! establish, not a port. Unlike FT8 (`ft8.rs`), which vendors a real
//! permissively-licensed C decoder (`ft8_lib`) via FFI instead of a
//! from-scratch DSP reimplementation, no equivalent exists for WSPR: the
//! real reference decoder (`wsprd`, part of WSJT-X) is GPL, and the
//! MIT-licensed reference actually consulted here (`weakmon`) is pure
//! Python, not a C library that could be FFI'd in the same way.
//!
//! ## Scope, deliberately narrower than a real reference decoder
//!
//! Per advisor review before this was written: **single-strongest-signal
//! only per search (`decode_band()` repeats the search over the rest of the band; there is no decode-and-subtract loop), and frequency drift fixed at
//! zero.** `weakmon`'s own `process()` runs two passes (decode, then
//! subtract every decode found and decode again) specifically to pull
//! multiple *simultaneous, overlapping* WSPR transmissions out of one
//! crowded band -- a real optimization layered on top of a working
//! single-signal decoder, not part of one. This module finds and decodes
//! the single strongest candidate only. It also does not search
//! frequency drift (a transmitter's own frequency changing slowly across
//! the 162-symbol transmission) at all -- `find_sync()`'s search only
//! ever evaluates zero drift. Both are real, known simplifications for a
//! first working version, not oversights; the noise-ladder fixtures this
//! module gets verified against (`wspr.rs`'s own `add_awgn()`) are
//! single-signal and drift-free, so this is exactly what step 6's real
//! verification can actually exercise.
//!
//! **A real finding from building this module's own tests, worth
//! carrying forward past this file**: `find_sync()` is a coherent
//! correlator, integrating a per-symbol statistic across all 162
//! symbols -- exactly the mechanism that lets real WSPR pull a
//! signal up from well below what a naive per-sample SNR would
//! suggest is detectable. That cuts both ways. While developing this
//! module's own noise-rejection test, subtracting a real transmission
//! from its own noisy version (`noisy - clean`) was tried first as "no
//! real signal present" -- even though the per-sample residual measured
//! a near-zero simple correlation coefficient (~0.009) with the
//! original signal, this search still detected it as a near-perfect
//! sync match (confirmed to be the real signal's own faint residual,
//! not a search artifact, by checking the identical noise against an
//! unrelated arbitrary pattern, which scored far lower). Two real
//! consequences: (1) "subtract the signal and call the remainder noise"
//! is not a valid way to construct a negative test case for this kind
//! of detector -- see `find_sync_and_decode_correctly_reject_
//! genuinely_independent_noise()`'s own doc comment for the corrected
//! methodology; and (2) this module's single-strongest-signal scope
//! (no decode-and-subtract loop, see above) means a real *adjacent*
//! WSPR transmission sharing the same band is a live, unexamined risk
//! for false sync -- not tested here, and not something the noise-only
//! rejection test above can stand in for. Worth real attention when
//! step 6 moves to actual band recordings, which routinely have more
//! than one WSPR signal in view.
//!
//! ## The core sync statistic (the real algorithmic fact taken from `weakmon`)
//!
//! WSPR's 4-FSK tone at real transmission position `i` encodes
//! `tone = 2*data_bit + sync_bit` (see `wspr.rs`'s own `wspr_encode_
//! symbols()`: `symbols[i] = 2 * interleaved[i] + SYNC_VECTOR[i]`), so
//! tones {0,2} are the "sync bit = 0" tones and {1,3} are "sync bit = 1"
//! tones, regardless of the (unknown, to be decoded) data bit. Since
//! `SYNC_VECTOR` is a fixed, publicly known 162-symbol pattern every
//! WSPR receiver already knows, the per-symbol statistic
//! `tt[i] = max(tone1,tone3) - max(tone0,tone2)` correlates strongly
//! with `SYNC_VECTOR` (remapped to ±1) if and only if the analysis
//! window is aligned to the real transmission's actual frequency and
//! timing -- a wrong frequency or timing hypothesis sees uncorrelated
//! tone energy instead. This is the one fact this module's entire search
//! (`find_sync()`) is built on: sweep frequency/timing hypotheses,
//! score each by this correlation, keep the best.
//!
//! Once the winning (frequency, timing) hypothesis is found, the known
//! sync bit at each position also tells the decoder which of the 4 tone
//! bins is "data bit = 0" evidence (`tone[sync_bit]`) and which is
//! "data bit = 1" evidence (`tone[2+sync_bit]`) -- `extract_symbol_
//! evidence()` below.
//!
//! ## Mapping FFT magnitudes onto the decoder's bipolar-Gaussian model
//!
//! `wspr_decode.rs`'s `fano_bit_metric()` assumes a bipolar Gaussian
//! channel (`r ≈ ±amplitude + N(0, noise_stddev²)`). Real FFT tone
//! magnitudes are not that -- they're Rayleigh/Rician-distributed and
//! strictly positive, and naively differencing two of them is not
//! automatically zero-mean-Gaussian or correctly scaled. Per advisor
//! review, this module picks the lower-new-code option deliberately (a
//! second option existed: a Bayes-combined two-probability metric
//! entry point mirroring Karn's own approach more closely, which
//! `weakmon` uses -- not built here): feed `r[i] = v1[i] - v0[i]`
//! directly into the existing bipolar metric, with `amplitude` and
//! `noise_stddev` estimated empirically from the same 162-symbol run
//! (`evidence_to_symbol_values()` below) rather than assumed. This is a
//! heuristic calibration, not a rigorously derived one -- what actually
//! validates or falsifies it is real measurement against the already-
//! recorded `wsprd` ground truth (`WSPR_DECODE_IMPLEMENTATION_PLAN.md`'s
//! own noise-ladder table), not a closed-form proof, consistent with
//! this codebase's own "measure, don't guess" discipline.
//!
//! One specific calibration choice within that heuristic, now settled by
//! measurement: `evidence_to_symbol_values()` computes
//! `noise_stddev = sqrt(var(winner) + var(loser))` (the sum, the standard
//! variance of a difference of independent quantities). The first version
//! averaged the two variances (`/2`); the sweeps recorded on
//! `evidence_to_symbol_values()` showed the summed form decodes
//! substantially more at the failure boundary, so it is the one in use.

use crate::wspr::{SYNC_VECTOR, WSPR_NUM_SYMBOLS, WSPR_SYMBOL_RATE_HZ};
use crate::wspr_decode::{
    deinterleave_symbol_values, sequential_decode_with_confidence_gate, ConfidenceGateError,
};
use rustfft::num_complex::Complex64;
use rustfft::FftPlanner;

/// Audio samples spanning one WSPR symbol at `sample_rate` -- also
/// exactly the STFT block length this module uses, since WSPR's own
/// tone spacing equals its symbol rate (`WSPR_SYMBOL_RATE_HZ`), so an
/// `spsym`-point FFT's own bin spacing lands exactly on WSPR's tone
/// spacing with no extra zero-padding needed.
// [@ANCHOR: samples_per_symbol]
fn samples_per_symbol(sample_rate: u32) -> usize {
    (sample_rate as f64 / WSPR_SYMBOL_RATE_HZ).round() as usize
}

/// The number of samples a full 162-symbol WSPR transmission occupies at
/// `sample_rate` -- exactly the width `find_sync()`'s own search window
/// needs starting at any candidate `start_sample`. Callers building
/// `max_start_sample` for `find_sync()`/`sync_search_and_decode()`/
/// `sync_search_and_decode_message()` MUST subtract this from their
/// buffer length, not pass the buffer length (or length - 1) directly:
/// `find_sync()` already probes every offset up to `max_start_sample`,
/// so an overlong `max_start_sample` doesn't find anything more (no
/// start offset beyond `buffer_len - required_window_samples()` can
/// ever contain a full window, so `spectrum_matrix()` just returns
/// `None` for those and the extra iterations are pure wasted search
/// cost) -- for a real ~125s accumulation buffer at 12kHz this
/// difference is roughly an order of magnitude more STFT work than the
/// search actually needs, which is what made the first real end-to-end
/// pipeline test (`wspr_decode_fires_at_a_real_utc_slot_boundary`) blow
/// through its own timeout: the search was still grinding through
/// offsets that could never contain a real window.
// [@ANCHOR: required_window_samples]
pub fn required_window_samples(sample_rate: u32) -> usize {
    WSPR_NUM_SYMBOLS * samples_per_symbol(sample_rate)
}

/// Decimates 48kHz mono audio down to WSPR's own native 12kHz sample
/// rate (a plain 4-sample box average -- crude but real low-pass
/// filtering, not a proper FIR decimator; upgrade to one if real
/// captures ever show aliasing artifacts this coarse a filter can't
/// reject). Real callers (`hams_local_relay`'s own digital-mode
/// pipeline, which runs its mic input at 48kHz) should decimate before
/// calling `find_sync()`/`sync_search_and_decode_message()`, not run
/// the search at 48kHz directly: `find_sync()`'s own search cost scales
/// with the FFT block size (`samples_per_symbol()`, itself proportional
/// to `sample_rate`), so running at 48kHz would cost ~4.6x an identical
/// search at 12kHz for the same time resolution -- the per-candidate
/// time step is `samples_per_symbol()/8`, which scales with the sample
/// rate the same way the FFT does, so decimating first is a pure win,
/// not a resolution/cost tradeoff. Just as importantly, this module's
/// own tests -- including `MIN_SYNC_SCORE`'s own measured calibration --
/// all run at 12kHz; decimating first keeps production audio on the
/// same, tested code path rather than an unmeasured 48kHz one. Any
/// trailing samples that don't fill a complete group of 4 are dropped,
/// not padded.
// [@ANCHOR: decimate_4x_box_average]
pub fn decimate_4x_box_average(samples: &[i16]) -> Vec<i16> {
    samples
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| {
            let sum: i32 = chunk.iter().map(|&s| s as i32).sum();
            (sum / 4) as i16
        })
        .collect()
}

/// Computes `|FFT(block)|` for each of the 162 symbol-length blocks
/// starting at `start_sample`, down-converting each block by
/// `sub_bin_hz_offset` first (multiplying by a complex exponential
/// before the FFT) so a candidate frequency that falls between two FFT
/// bins can still be evaluated at exact-bin precision after the shift --
/// the same purpose `weakmon`'s own `freq_shift()`-before-FFT step
/// serves, reimplemented directly against `rustfft` rather than ported.
/// Returns only the bins in `[bin_lo, bin_hi_inclusive]` (the search
/// band plus 3 extra bins so the top candidate's 4th tone is still
/// covered), computed once and shared across every candidate base bin
/// in that range -- `weakmon`'s own `coarse()` does the same sharing
/// (one `rfft` per block covers every bin at once), which is what makes
/// scanning many candidate frequencies computationally tractable instead
/// of re-running a whole 162-block STFT per candidate bin.
/// `fft` must already be planned for exactly `samples_per_symbol(sample_
/// rate)` points -- callers that invoke this many times for the same
/// `sample_rate` (`find_sync()`'s own search loop) plan it once and pass
/// it down, rather than this function re-planning (and `FftPlanner`
/// re-searching for a fast factorization of the block size) on every
/// single call, the one real per-candidate cost in the whole search.
///
/// Returns `None` (never panics) both when `samples` is too short for a
/// full 162-symbol window at `start_sample`, AND when `[bin_lo,
/// bin_hi_inclusive]` doesn't fit inside the `spsym`-point complex FFT's
/// own valid bin range `0..spsym` -- a real, previously-unguarded second
/// precondition alongside the length one: a caller-supplied frequency
/// (`find_sync()`'s own `freq_hi_hz`, or the `base_hz` behind `extract_
/// all_four_tone_magnitudes()`) that's out of range for `sample_rate`
/// (above Nyquist, or the result of an upstream NaN/infinity) used to
/// reach a raw `buf[bin]` index here and panic instead of returning the
/// same graceful "no candidate" `None` the length check already gives a
/// too-short buffer -- see `find_sync()`'s and `extract_all_four_tone_
/// magnitudes()`'s own doc comments for the caller-side range checks
/// that make this defense-in-depth (both callers already reject an
/// out-of-range frequency before ever computing a `bin_lo`/`bin_hi_
/// inclusive` this function would refuse), not the only guard.
// [@ANCHOR: spectrum_matrix]
fn spectrum_matrix(
    samples: &[i16],
    sample_rate: u32,
    fft: &dyn rustfft::Fft<f64>,
    bin_lo: usize,
    bin_hi_inclusive: usize,
    sub_bin_hz_offset: f64,
    start_sample: usize,
) -> Option<Vec<Vec<f64>>> {
    let spsym = samples_per_symbol(sample_rate);
    if start_sample + WSPR_NUM_SYMBOLS * spsym > samples.len() {
        return None;
    }
    if bin_hi_inclusive < bin_lo || bin_hi_inclusive >= spsym {
        return None;
    }
    Some(
        (0..WSPR_NUM_SYMBOLS)
            .map(|sym| {
                block_spectrum(
                    samples,
                    sample_rate,
                    fft,
                    bin_lo,
                    bin_hi_inclusive,
                    sub_bin_hz_offset,
                    start_sample + sym * spsym,
                )
            })
            .collect(),
    )
}

/// One row of `spectrum_matrix()`: the `[bin_lo, bin_hi_inclusive]` magnitudes of the
/// `samples_per_symbol()`-point block starting at `block_start`, down-converted by
/// `sub_bin_hz_offset`. The down-conversion's phase restarts at zero for every block, so the
/// result depends only on `block_start` and `sub_bin_hz_offset`, never on which candidate start
/// offset or symbol index asked for it. `find_sync()` relies on that to compute each block once.
/// Callers must already have checked that the block lies inside `samples` and the bin range
/// inside the transform, as `spectrum_matrix()` does.
// [@ANCHOR: block_spectrum]
fn block_spectrum(
    samples: &[i16],
    sample_rate: u32,
    fft: &dyn rustfft::Fft<f64>,
    bin_lo: usize,
    bin_hi_inclusive: usize,
    sub_bin_hz_offset: f64,
    block_start: usize,
) -> Vec<f64> {
    let spsym = samples_per_symbol(sample_rate);
    let two_pi = std::f64::consts::TAU;
    let mut buf: Vec<Complex64> = (0..spsym)
        .map(|n| {
            let sample = samples[block_start + n] as f64;
            let phase = -two_pi * sub_bin_hz_offset * (n as f64) / (sample_rate as f64);
            Complex64::new(sample * phase.cos(), sample * phase.sin())
        })
        .collect();
    fft.process(&mut buf);
    (bin_lo..=bin_hi_inclusive)
        .map(|bin| buf[bin].norm())
        .collect()
}

// [@ANCHOR: tone_magnitudes_from_matrix]
fn tone_magnitudes_from_matrix<Row: AsRef<[f64]>>(
    mat: &[Row],
    bin_lo: usize,
    base_bin: usize,
) -> [[f64; 4]; WSPR_NUM_SYMBOLS] {
    let mut out = [[0.0f64; 4]; WSPR_NUM_SYMBOLS];
    let j0 = base_bin - bin_lo;
    for sym in 0..WSPR_NUM_SYMBOLS {
        for (tone, slot) in out[sym].iter_mut().enumerate() {
            *slot = mat[sym].as_ref()[j0 + tone];
        }
    }
    out
}

/// `SYNC_VECTOR` remapped to ±1, the target this module's own sync
/// statistic gets correlated against.
// [@ANCHOR: sync_pattern]
fn sync_pattern() -> [f64; WSPR_NUM_SYMBOLS] {
    let mut p = [0.0f64; WSPR_NUM_SYMBOLS];
    for i in 0..WSPR_NUM_SYMBOLS {
        p[i] = if SYNC_VECTOR[i] == 1 { 1.0 } else { -1.0 };
    }
    p
}

/// `tt[i] = max(tone1,tone3) - max(tone0,tone2)`, raw (not yet scaled or
/// normalized) -- see this module's own doc comment for why this
/// specific statistic correlates with `SYNC_VECTOR` exactly when the
/// analysis window is correctly aligned. See `cosine_score()` below for
/// how this gets turned into a comparable, bounded score across
/// candidates.
// [@ANCHOR: sync_statistic]
fn sync_statistic(tone_mags: &[[f64; 4]; WSPR_NUM_SYMBOLS]) -> [f64; WSPR_NUM_SYMBOLS] {
    let mut tt = [0.0f64; WSPR_NUM_SYMBOLS];
    for i in 0..WSPR_NUM_SYMBOLS {
        let syncs0 = tone_mags[i][0].max(tone_mags[i][2]);
        let syncs1 = tone_mags[i][1].max(tone_mags[i][3]);
        tt[i] = syncs1 - syncs0;
    }
    tt
}

/// Cosine similarity between `tt` and `pattern` (`sum(tt[i]*pattern[i])
/// / (||tt|| * ||pattern||)`), bounded in `[-1, 1]` and equal to 1.0
/// only when `tt` is an exact positive scalar multiple of `pattern` --
/// **not** `weakmon`'s own `numpy.correlate(tt/mean(abs(tt)), pattern)`
/// approach (dividing by the mean absolute value instead of the L2
/// norm), which was tried here first and found to be a real, serious
/// bug (not just a cosmetic scaling difference): since `pattern[i]` is
/// always exactly ±1, dividing `tt` by `mean(|tt|)` makes the resulting
/// score EXACTLY 162 (the maximum) whenever every single `tt[i]` merely
/// has the same SIGN as `pattern[i]`, regardless of how large or small
/// each `tt[i]`'s own magnitude is relative to the others -- the
/// statistic collapses to one bit of information ("did every sign
/// agree") and throws away the magnitude evidence that should separate
/// a real transmission from a coincidental sign match. Confirmed
/// directly: real, non-clipped, near-white Gaussian noise (no WSPR
/// transmission anywhere in the tested audio) reliably found a
/// `find_sync()` candidate scoring the exact theoretical maximum under
/// the mean-abs version, which `sequential_decode_with_confidence_
/// gate()` then accepted as a confident, wrong decode -- exactly the
/// silent-wrong-answer failure class this codebase's own fail-fast
/// convention exists to prevent, now caught before this module was ever
/// committed rather than found later against real captures. L2
/// normalization instead gives a proper, smoothly graded correlation
/// coefficient that a real signal's own strong magnitude separation
/// (not just sign agreement) pushes toward 1.0, and pure noise does not
/// -- see `find_sync_score_on_pure_noise_is_far_below_a_real_signals_
/// score` (renamed from this bug's own original diagnostic test) for
/// the real, measured separation this version achieves.
// [@ANCHOR: cosine_score]
fn cosine_score(tt: &[f64; WSPR_NUM_SYMBOLS], pattern: &[f64; WSPR_NUM_SYMBOLS]) -> f64 {
    let dot: f64 = tt.iter().zip(pattern.iter()).map(|(a, b)| a * b).sum();
    let tt_norm: f64 = tt.iter().map(|v| v * v).sum::<f64>().sqrt();
    let pattern_norm: f64 = (WSPR_NUM_SYMBOLS as f64).sqrt(); // pattern[i] = ±1 always.
    if tt_norm > 0.0 {
        dot / (tt_norm * pattern_norm)
    } else {
        0.0
    }
}

/// `find_sync()`'s own default minimum acceptable `sync_score` --
/// candidates scoring below this are treated as "no real signal found"
/// (`None`), not returned as a false best-effort guess. Measured (not
/// guessed), the same "measure, don't guess" discipline as `wspr_
/// decode.rs`'s own `MIN_ACCEPTABLE_METRIC`: genuinely independent
/// noise (no real WSPR transmission anywhere in the tested audio, 5
/// different seeds) scored at most ~0.29 under `cosine_score()`; a real
/// transmission, swept down to -30dB (near `wsprd`'s own real
/// sensitivity floor, per `WSPR_DECODE_IMPLEMENTATION_PLAN.md`'s own
/// noise-ladder table), scored at least ~0.65. `0.4` sits between those
/// two measured ENDPOINTS, not picked by curve-fitting a single test
/// case -- but the region between them is NOT itself characterized: 0.29
/// is the max of 5 seeds at one noise level, not a swept maximum, and
/// -30dB is exactly where `wsprd` itself goes seed-dependent per the
/// noise-ladder table, so there is no measurement of how the score
/// actually behaves for real signals weaker than -30dB or for noise
/// levels/realizations beyond those 5 seeds. Treat `0.4` as a real,
/// reasoned starting point sitting in a real gap, not as a corridor
/// that's been swept end to end. Like `MIN_ACCEPTABLE_METRIC`, this is a
/// caller-supplied argument on `find_sync()`/`sync_search_and_decode()`
/// (not a hardcoded internal constant) -- pass `f64::NEG_INFINITY` for
/// the raw, ungated best-effort candidate instead (deliberately
/// bypassing this gate, not a bug when a caller does it on purpose; see
/// this module's own test of the same name suffix for an example). The
/// right false-accept/false-reject tradeoff otherwise depends on the
/// caller (a public-database WSPR spot wants a stricter bar than a
/// local display). A finding worth keeping in view for step 6's real-
/// capture verification, not treated as closed: this default's margin
/// was measured against SYNTHETIC noise and synthetic-plus-noise
/// signals only, not real receiver noise or real off-frequency
/// interference (including a second, real, adjacent WSPR transmission
/// -- see this module's own "Scope" doc comment above), which may have
/// different spectral character than simulated white Gaussian noise.
pub const MIN_SYNC_SCORE: f64 = 0.4;

/// The winning (frequency, timing) hypothesis `find_sync()` found, plus
/// its own raw correlation score (higher is a stronger sync match --
/// not itself a calibrated probability or SNR estimate, just a ranking
/// statistic across candidates within one search). Guaranteed `>=` the
/// `min_sync_score` the caller passed to `find_sync()`.
// [@ANCHOR: wspr_sync_sync_result_struct]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SyncResult {
    pub base_hz: f64,
    pub start_sample: usize,
    pub sync_score: f64,
}

/// Searches candidate base frequencies in `[freq_lo_hz, freq_hi_hz]` (in
/// `WSPR_SYMBOL_RATE_HZ`-wide bins, each also probed at `sub_bin_steps`
/// fractional offsets within the bin) and candidate start sample offsets
/// in `[0, max_start_sample]` (stepped every `samples_per_symbol()/8`),
/// scoring each by `cosine_score()`'s own correlation of `sync_
/// statistic()` against `sync_pattern()`. Returns the single
/// best-scoring candidate, or `None` if `samples` is too short for even
/// one full 162-symbol window, OR `freq_lo_hz`/`freq_hi_hz` don't
/// describe a valid, in-range search band for `sample_rate` (non-finite,
/// negative, empty/inverted, or `freq_hi_hz` above the Nyquist frequency
/// `sample_rate/2` -- searching above Nyquist is physically meaningless
/// for a real-valued sampled signal, not just an arbitrary cutoff), OR
/// the best candidate found still scored below `min_sync_score` (pass
/// `MIN_SYNC_SCORE` for the documented, measured default -- see its own
/// doc comment for what it protects against and why it's a
/// caller-supplied argument, not a hardcoded gate). None of these three
/// preconditions are distinguished in the returned `Option` -- a caller
/// needing to tell them apart should check its own inputs first. Bug
/// found and fixed 2026-09-10: prior to the Nyquist/finiteness check,
/// an out-of-range (or NaN/infinite) `freq_hi_hz` reached raw bin-index
/// arithmetic instead of hitting this same graceful `None` a too-short
/// buffer already got -- see `find_sync_returns_none_instead_of_
/// panicking_on_a_freq_hi_hz_above_nyquist`/`..._on_a_non_finite_freq_
/// hi_hz` below. Single-strongest-signal only, zero drift only -- see
/// this module's own doc comment on scope. `sync_score` on a returned
/// result is a real, bounded (`[-1, 1]`) correlation coefficient, not a
/// raw/unbounded statistic -- see `cosine_score()`'s own doc comment for
/// why that distinction is load-bearing, not cosmetic.
// [@ANCHOR: find_sync]
pub fn find_sync(
    samples: &[i16],
    sample_rate: u32,
    freq_lo_hz: f64,
    freq_hi_hz: f64,
    max_start_sample: usize,
    min_sync_score: f64,
) -> Option<SyncResult> {
    let bin_hz = WSPR_SYMBOL_RATE_HZ;
    // Explicit, not just implied by the checks below (which do already
    // reject it, since `nyquist_hz` becomes `0.0` and `freq_hi_hz` must
    // be `> freq_lo_hz >= 0.0`, hence `> 0.0 == nyquist_hz` -- but a
    // degenerate `sample_rate` deserves its own named guard rather than
    // relying on that derivation staying correct if this function's
    // other checks are ever edited).
    if sample_rate == 0 {
        return None;
    }
    let nyquist_hz = sample_rate as f64 / 2.0;
    if !freq_lo_hz.is_finite()
        || !freq_hi_hz.is_finite()
        || freq_lo_hz < 0.0
        || freq_hi_hz <= freq_lo_hz
        || freq_hi_hz > nyquist_hz
    {
        return None;
    }
    let bin_lo = (freq_lo_hz / bin_hz).floor() as usize;
    // +3 so the top candidate base bin's 4th tone (base_bin+3) is still
    // inside the shared spectrum_matrix() window.
    let bin_hi = (freq_hi_hz / bin_hz).ceil() as usize + 3;
    let spsym = samples_per_symbol(sample_rate);
    let sub_bin_steps = 8usize;
    // Time-offset search resolution: a residual timing error up to half
    // this step leaks adjacent-symbol energy into each STFT block
    // (samples from the wrong symbol land inside the "current" block),
    // degrading tone-magnitude accuracy -- this is not a free parameter
    // with no accuracy consequence, it's a real coarse/fine tradeoff
    // step 6's calibration against the noise-ladder ground truth still
    // needs to characterize, not just this step's own clean/moderate-
    // noise tests (which only prove the search converges at all).
    let time_step = (spsym / 8).max(1);
    let pattern = sync_pattern();
    // Planned once and shared across every (sub_bin_offset, start_
    // sample) candidate in the search below, not re-planned per call --
    // see spectrum_matrix()'s own doc comment on why that matters here.
    let mut planner = FftPlanner::<f64>::new();
    let fft = planner.plan_fft_forward(spsym);

    // Consecutive start offsets are `time_step` apart and `time_step` divides `spsym`, so symbol
    // blocks from different start offsets land on the same sample positions over and over: a
    // 120s window at 12kHz has about 17,800 (start offset, symbol) pairs per sub-bin offset but
    // only about 1,440 distinct blocks. `block_spectrum()`'s result depends only on the block's
    // position and sub-bin offset, so each is computed once here and reused. Measured
    // 2026-09-16 on a Raspberry Pi 400, before this cache: 110s of `find_sync()` per 120s WSPR
    // slot (hams_com `docs/proposals/RASPBERRY_PI_400_500_QUALIFICATION.md` Phase 9). The
    // search order, and so tie-breaking between equal scores, is unchanged, and
    // `find_sync_matches_the_uncached_reference_search` checks the result is identical.
    // Blocks behind the current start offset are never needed again and are dropped.
    let mut block_cache: Vec<std::collections::HashMap<usize, Vec<f64>>> =
        vec![std::collections::HashMap::new(); sub_bin_steps];
    let mut best: Option<SyncResult> = None;
    let mut start_sample = 0usize;
    loop {
        for (sub, cache) in block_cache.iter_mut().enumerate() {
            let sub_bin_hz_offset = (sub as f64) * bin_hz / (sub_bin_steps as f64);
            // Same preconditions `spectrum_matrix()` checks before touching a block.
            if start_sample + WSPR_NUM_SYMBOLS * spsym > samples.len()
                || bin_hi < bin_lo
                || bin_hi >= spsym
            {
                continue;
            }
            cache.retain(|&block_start, _| block_start >= start_sample);
            for sym in 0..WSPR_NUM_SYMBOLS {
                let block_start = start_sample + sym * spsym;
                cache.entry(block_start).or_insert_with(|| {
                    block_spectrum(
                        samples,
                        sample_rate,
                        fft.as_ref(),
                        bin_lo,
                        bin_hi,
                        sub_bin_hz_offset,
                        block_start,
                    )
                });
            }
            let mat: Vec<&Vec<f64>> = (0..WSPR_NUM_SYMBOLS)
                .map(|sym| &cache[&(start_sample + sym * spsym)])
                .collect();
            for base_bin in bin_lo..=(bin_hi - 3) {
                let tone_mags = tone_magnitudes_from_matrix(&mat, bin_lo, base_bin);
                let tt = sync_statistic(&tone_mags);
                let score = cosine_score(&tt, &pattern);
                if best.as_ref().is_none_or(|b| score > b.sync_score) {
                    best = Some(SyncResult {
                        base_hz: (base_bin as f64) * bin_hz + sub_bin_hz_offset,
                        start_sample,
                        sync_score: score,
                    });
                }
            }
        }
        // No later start can fit a whole 162-symbol window either, so stop here instead of
        // stepping through every remaining start up to a huge `max_start_sample`.
        if start_sample >= max_start_sample
            || start_sample + WSPR_NUM_SYMBOLS * spsym > samples.len()
        {
            break;
        }
        start_sample = (start_sample + time_step).min(max_start_sample);
    }
    best.filter(|b| b.sync_score >= min_sync_score)
}

/// For a known (or `find_sync()`-recovered) `base_hz`/`start_sample`,
/// extracts per-real-transmitted-symbol `[v0, v1]` tone-magnitude
/// evidence: `v0` is the magnitude of whichever tone bin the known
/// `SYNC_VECTOR` bit at that position says is "data bit = 0" evidence
/// (tone index = the sync bit), `v1` is "data bit = 1" evidence (tone
/// index = 2 + sync bit) -- see this module's own doc comment for why
/// this specific pair is the right one to read off. Returned in real
/// transmission order (matching `wspr.rs`'s own `SYNC_VECTOR`/
/// `interleave_permutation()` target-array indexing), NOT yet
/// de-interleaved into the decoder's encoder-order convention -- see
/// `evidence_to_symbol_values()` below for that step. Returns `None`
/// (never panics) if `samples` is too short for a full window at
/// `start_sample`, OR `base_hz` is non-finite, negative, or above the
/// Nyquist frequency `sample_rate/2` for `sample_rate` -- see
/// `extract_all_four_tone_magnitudes()`'s own doc comment for why that
/// range check exists (a real bug found and fixed here 2026-09-10, not
/// a defensive-only addition).
// [@ANCHOR: extract_symbol_evidence]
pub fn extract_symbol_evidence(
    samples: &[i16],
    sample_rate: u32,
    base_hz: f64,
    start_sample: usize,
) -> Option<[[f64; 2]; WSPR_NUM_SYMBOLS]> {
    let tone_mags = extract_all_four_tone_magnitudes(samples, sample_rate, base_hz, start_sample)?;

    let mut evidence = [[0.0f64; 2]; WSPR_NUM_SYMBOLS];
    for i in 0..WSPR_NUM_SYMBOLS {
        let sync_bit = SYNC_VECTOR[i] as usize;
        evidence[i][0] = tone_mags[i][sync_bit];
        evidence[i][1] = tone_mags[i][2 + sync_bit];
    }
    Some(evidence)
}

/// Shared FFT step behind `extract_symbol_evidence()`, factored out so
/// diagnostics can also read the two tone bins `extract_symbol_evidence()`
/// itself discards (indices `1 - sync_bit`/`3 - sync_bit` at each symbol --
/// per `wspr.rs`'s own `symbols[i] = 2 * interleaved[i] + SYNC_VECTOR[i]`
/// encoding, these two bins can NEVER carry the real transmitted tone given
/// the already-known sync bit, so they are a clean, always-pure-noise
/// reference at each symbol position, uncontaminated by the winner/loser
/// max/min selection bias `evidence_to_symbol_values()`'s own calibration
/// has -- see `diagnostic_clean_noise_reference_from_impossible_tones`.
///
/// Validates `base_hz` before doing any bin arithmetic with it (finite,
/// non-negative, and no higher than the Nyquist frequency `sample_rate/2`
/// -- a tone above Nyquist can't be represented by this FFT anyway), and
/// returns `None` rather than proceeding when it isn't. **Bug found and
/// fixed 2026-09-10**: before this check existed, a non-finite (NaN/
/// infinity) or merely out-of-range-for-`sample_rate` `base_hz` reached
/// `(base_hz / bin_hz).round().max(0.0) as usize` and then `base_bin +
/// 3` directly -- confirmed to panic two different ways depending on the
/// exact value: `base_hz = f64::INFINITY` overflowed the `base_bin + 3`
/// `usize` addition ("attempt to add with overflow", since Rust's
/// float-to-int cast saturates infinity to `usize::MAX` rather than
/// panicking on the cast itself), while a large-but-finite `base_hz`
/// close to or above `sample_rate` (e.g. `11999.0` at a 12kHz
/// `sample_rate`, still a plausible value for a caller that mixed up a
/// dial/RF frequency with an audio baseband frequency, or paired the
/// wrong `sample_rate` with an already-decimated buffer) reached
/// `spectrum_matrix()`'s own `buf[bin].norm()` with a bin index past the
/// `spsym`-point FFT's own valid range, panicking with a plain "index
/// out of bounds" instead. Both are now caught here, before either kind
/// of arithmetic runs, and turned into this function's own already-
/// documented `None` ("no candidate"/"invalid input") outcome instead of
/// a crash -- exactly the same graceful-`None` contract this function
/// (and `find_sync()`, which had the identical gap on its own
/// `freq_hi_hz` -- see that function's own doc comment) already gives
/// for a too-short `samples` buffer, just extended to cover the other
/// real precondition (a `base_hz`/`sample_rate` pairing this FFT can
/// actually represent) that wasn't previously checked at all. See
/// `extract_all_four_tone_magnitudes_returns_none_instead_of_panicking_
/// on_a_non_finite_or_out_of_range_base_hz` below for the regression
/// test.
// [@ANCHOR: extract_all_four_tone_magnitudes]
fn extract_all_four_tone_magnitudes(
    samples: &[i16],
    sample_rate: u32,
    base_hz: f64,
    start_sample: usize,
) -> Option<[[f64; 4]; WSPR_NUM_SYMBOLS]> {
    let bin_hz = WSPR_SYMBOL_RATE_HZ;
    // `sample_rate == 0` is checked explicitly, separately from the
    // `base_hz > nyquist_hz` check below: with `sample_rate == 0`,
    // `nyquist_hz` is itself `0.0`, so `base_hz == 0.0` (a real
    // possibility, not just a contrived value -- `find_sync()`'s own
    // detected `base_hz` could plausibly be `0.0` for genuinely
    // signal-free input) would pass `base_hz > nyquist_hz` (`0.0 >
    // 0.0` is `false`) and reach `samples_per_symbol(0) == 0` below,
    // an FFT block size this function has never been exercised at.
    if sample_rate == 0 {
        return None;
    }
    let nyquist_hz = sample_rate as f64 / 2.0;
    if !base_hz.is_finite() || base_hz < 0.0 || base_hz > nyquist_hz {
        return None;
    }
    let base_bin = (base_hz / bin_hz).round().max(0.0) as usize;
    let sub_bin_hz_offset = base_hz - (base_bin as f64) * bin_hz;
    let spsym = samples_per_symbol(sample_rate);
    let mut planner = FftPlanner::<f64>::new();
    let fft = planner.plan_fft_forward(spsym);
    let mat = spectrum_matrix(
        samples,
        sample_rate,
        fft.as_ref(),
        base_bin,
        base_bin + 3,
        sub_bin_hz_offset,
        start_sample,
    )?;
    Some(tone_magnitudes_from_matrix(&mat, base_bin, base_bin))
}

/// The other half of `extract_all_four_tone_magnitudes()`'s output --
/// per symbol position, the two FFT bins that `extract_symbol_evidence()`
/// itself never reads (indices `1 - sync_bit`/`3 - sync_bit`, per
/// `wspr.rs`'s own `symbols[i] = 2 * interleaved[i] + SYNC_VECTOR[i]`
/// encoding). These can NEVER carry the real transmitted tone given the
/// already-known sync bit, so they are a clean, always-pure-noise
/// reference at each symbol position, free of `evidence_to_symbol_
/// values()`'s own winner/loser order-statistics bias -- exactly the
/// "impossible tone" reference the Per-Symbol Channel Model Redesign
/// (`docs/proposals/WSPR_DECODE_IMPLEMENTATION_PLAN.md`) uses to build a
/// local per-symbol noise_stddev estimate. Returned in real transmission
/// order, same convention as `extract_symbol_evidence()`. Same `None`
/// contract as `extract_symbol_evidence()` (too-short buffer, or a
/// non-finite/out-of-Nyquist-range `base_hz`) -- both go through the
/// same validated `extract_all_four_tone_magnitudes()`.
// [@ANCHOR: extract_impossible_tone_evidence]
pub fn extract_impossible_tone_evidence(
    samples: &[i16],
    sample_rate: u32,
    base_hz: f64,
    start_sample: usize,
) -> Option<[[f64; 2]; WSPR_NUM_SYMBOLS]> {
    let tone_mags = extract_all_four_tone_magnitudes(samples, sample_rate, base_hz, start_sample)?;
    let mut evidence = [[0.0f64; 2]; WSPR_NUM_SYMBOLS];
    for i in 0..WSPR_NUM_SYMBOLS {
        let sync_bit = SYNC_VECTOR[i] as usize;
        evidence[i][0] = tone_mags[i][1 - sync_bit];
        evidence[i][1] = tone_mags[i][3 - sync_bit];
    }
    Some(evidence)
}

/// Sliding-window half-width (in symbols) used to compute a LOCAL
/// per-symbol `amplitude`/`noise_stddev` estimate instead of one global
/// pair -- see `docs/proposals/WSPR_DECODE_IMPLEMENTATION_PLAN.md`'s own
/// "Per-Symbol Channel Model Redesign" section for the full evidence
/// this responds to (a decisive diagnostic showed the decoder's search
/// algorithm and branch-metric formula are sound; the single global
/// scalar pair is the wrong *shape* to describe real per-symbol-varying
/// channel reliability at low SNR).
///
/// K=40 (half-width 20, i.e. each symbol's estimate pools itself plus 20
/// neighbors on each side) was chosen empirically, not from the doc's
/// own initial K=9-16 starting-point guess -- `diagnostic_windowed_
/// winner_loser_estimator_sweep_at_the_failure_boundary` swept half-
/// widths 8/20/40 (paired with the summed-variance noise formula
/// `evidence_to_symbol_values_windowed()`'s own doc comment describes);
/// half-widths 20 and 40 tied for the best measured -30dB result (6/15
/// correct), half-width 8 did meaningfully worse (5/15). 20 was kept
/// over the tied 40 as the more locally-responsive of the two, on the
/// (untested) theory that a narrower window should track genuine local
/// channel variation more closely -- a real, honest tie-break judgment
/// call, not a result the sweep itself distinguished.
const CHANNEL_ESTIMATE_WINDOW_HALF_WIDTH: usize = 20;

/// Converts `extract_symbol_evidence()`'s real, positive tone-magnitude
/// pairs into the bipolar-Gaussian `(symbol_values, amplitude,
/// noise_stddev)` `wspr_decode.rs`'s `sequential_decode()` family
/// expects -- see this module's own doc comment ("Mapping FFT
/// magnitudes...") for the calibration this implements and why it's a
/// heuristic, not a derivation. `symbol_values[i] = v1[i] - v0[i]` (still
/// in real transmission order, matching `extract_symbol_evidence()`'s
/// own convention -- callers pass all three returned arrays through
/// `deinterleave_symbol_values()` before calling the decoder, same as
/// `wspr_decode.rs`'s own tests do, so `amplitude[p]`/`noise_stddev[p]`
/// line up positionally with `channel_bit_values[p]` after that step).
///
/// `amplitude`/`noise_stddev` are LOCAL, per-symbol estimates
/// (Per-Symbol Channel Model Redesign), not the single global pair this
/// function used to return before 2026-09-01 -- each symbol position `i`
/// pools a sliding window of `2*CHANNEL_ESTIMATE_WINDOW_HALF_WIDTH+1`
/// neighboring symbols (clamped at the transmission's own start/end,
/// never wrapping): windowed winner/loser separation (`amplitude[i] =
/// mean(winner) - mean(loser)`, same calculation this function always
/// used, just localized instead of pooled over all 162 symbols) and
/// windowed **summed** (not averaged) per-bin variance (`noise_stddev[i]
/// = sqrt(winvar + losevar)`, NOT the old `/2` -- see below for why).
///
/// **Real, measured history behind this specific formula (2026-09-01)**:
/// the design doc's own PREFERRED first candidate -- a windowed clean-
/// noise reference from `extract_impossible_tone_evidence()`'s
/// guaranteed-pure-noise bins, order-statistics-bias-free by
/// construction -- was built, measured, and found to give ZERO correct
/// decodes at the real failing SNR range (-30dB and below) across every
/// window half-width tested (2, 4, 8, 20, 40, 81, 161 -- the full range
/// from maximally local to fully global), including a regression at
/// -30dB relative to the pre-redesign baseline (1/5 correct -> 0/5). A
/// direct scale-ratio check (`diagnostic_clean_noise_reference_from_
/// impossible_tones`) ruled out a units/scale bug as the explanation
/// (clean-vs-raw ratio stayed within ~0.97-1.14 near the boundary, not a
/// 2x-or-more mismatch) -- the clean reference is a genuinely worse
/// noise estimator at these SNRs, not merely mis-scaled. This is now
/// confirmed at every window size, not just the doc's own already-
/// recorded global-scope finding ("performs worse, not better").
/// `extract_impossible_tone_evidence()`/`evidence_to_symbol_values_
/// windowed_clean_reference()` remain in this module purely as the
/// tested, reproducible record of that finding (`diagnostic_window_
/// half_width_sweep_at_the_failure_boundary`), not as production code.
///
/// The design doc's OTHER candidate -- windowed winner/loser, the same
/// mechanism the pre-redesign global scalar always used, just localized
/// -- was tried next (`diagnostic_windowed_winner_loser_estimator_sweep_
/// at_the_failure_boundary`) and gave a real, if partial, win: summing
/// the per-bin variances (`sqrt(winvar+losevar)`, matching the direction
/// the pre-redesign `diagnostic_noise_stddev_scale_factor_sweep_at_the_
/// failure_boundary` already found helpful) at `window_half_width=20`
/// roughly TRIPLED the -30dB correct-decode rate relative to the
/// pre-redesign baseline (1/5 -> up to 6/15 in the 15-seed sweep, i.e.
/// ~20% -> ~40%), with no combination tested regressing below the
/// baseline anywhere. The amplitude order-statistics debias term the
/// design doc also suggested trying alongside this (`amplitude - k *
/// noise_stddev_raw`) was swept too and made results WORSE at every
/// point tested, so it is deliberately NOT applied here. This does NOT
/// close the deeper part of the gap -- -31.5dB and below stayed at 0/15
/// across every combination swept, matching the pre-redesign baseline's
/// own 0/5 there. See `docs/proposals/WSPR_DECODE_IMPLEMENTATION_PLAN.md`'s
/// own "Built, and partially measured to work" section for the full
/// writeup and the real, still-open remainder of the gap.
// [@ANCHOR: evidence_to_symbol_values]
pub fn evidence_to_symbol_values(
    evidence: &[[f64; 2]; WSPR_NUM_SYMBOLS],
) -> (
    [f64; WSPR_NUM_SYMBOLS],
    [f64; WSPR_NUM_SYMBOLS],
    [f64; WSPR_NUM_SYMBOLS],
) {
    evidence_to_symbol_values_windowed(evidence, CHANNEL_ESTIMATE_WINDOW_HALF_WIDTH)
}

/// `evidence_to_symbol_values()`'s actual implementation, parameterized
/// on the window half-width so diagnostics/tests can sweep it directly
/// rather than only through the fixed public constant -- see `docs/
/// proposals/WSPR_DECODE_IMPLEMENTATION_PLAN.md`'s own K-tuning writeup
/// for the sweep this was measured against.
// [@ANCHOR: evidence_to_symbol_values_windowed]
fn evidence_to_symbol_values_windowed(
    evidence: &[[f64; 2]; WSPR_NUM_SYMBOLS],
    window_half_width: usize,
) -> (
    [f64; WSPR_NUM_SYMBOLS],
    [f64; WSPR_NUM_SYMBOLS],
    [f64; WSPR_NUM_SYMBOLS],
) {
    let mut symbol_values = [0.0f64; WSPR_NUM_SYMBOLS];
    let mut winners = [0.0f64; WSPR_NUM_SYMBOLS];
    let mut losers = [0.0f64; WSPR_NUM_SYMBOLS];
    for i in 0..WSPR_NUM_SYMBOLS {
        let v0 = evidence[i][0];
        let v1 = evidence[i][1];
        symbol_values[i] = v1 - v0;
        winners[i] = v0.max(v1);
        losers[i] = v0.min(v1);
    }

    // Floors applied per-window below (not just once at the end): a
    // pathological all-zero or all-equal window (e.g. silence) must not
    // hand the decoder a zero/negative amplitude or a zero noise_stddev
    // for ANY symbol position -- both would make fano_bit_metric()'s
    // Gaussian shape (and its log2()) undefined or degenerate rather
    // than just producing a low-confidence (correctly rejected) decode.
    let mut amplitude = [0.0f64; WSPR_NUM_SYMBOLS];
    let mut noise_stddev = [0.0f64; WSPR_NUM_SYMBOLS];
    for i in 0..WSPR_NUM_SYMBOLS {
        let lo = i.saturating_sub(window_half_width);
        let hi = (i + window_half_width).min(WSPR_NUM_SYMBOLS - 1);
        let window_n = (hi - lo + 1) as f64;

        let win_winmean = winners[lo..=hi].iter().sum::<f64>() / window_n;
        let win_losemean = losers[lo..=hi].iter().sum::<f64>() / window_n;
        amplitude[i] = (win_winmean - win_losemean).max(1e-9);

        let winvar = winners[lo..=hi]
            .iter()
            .map(|x| (x - win_winmean) * (x - win_winmean))
            .sum::<f64>()
            / window_n;
        let losevar = losers[lo..=hi]
            .iter()
            .map(|x| (x - win_losemean) * (x - win_losemean))
            .sum::<f64>()
            / window_n;
        // Summed, not averaged (no `/2`) -- see this function's own
        // caller doc comment for the measured evidence behind this.
        noise_stddev[i] = (winvar + losevar).sqrt().max(1e-9);
    }

    (symbol_values, amplitude, noise_stddev)
}

/// The design doc's originally-preferred candidate estimator -- kept as
/// a diagnostic-only historical record (see `evidence_to_symbol_values()`'s
/// own doc comment for why it isn't production code): windowed local
/// noise_stddev from `extract_impossible_tone_evidence()`'s guaranteed-
/// pure-noise samples instead of winner/loser variance. `amplitude` here
/// still comes from the same windowed winner/loser calculation --  only
/// `noise_stddev`'s source differs from `evidence_to_symbol_values_
/// windowed()` above.
// [@ANCHOR: evidence_to_symbol_values_windowed_clean_reference]
fn evidence_to_symbol_values_windowed_clean_reference(
    evidence: &[[f64; 2]; WSPR_NUM_SYMBOLS],
    impossible_tone_evidence: &[[f64; 2]; WSPR_NUM_SYMBOLS],
    window_half_width: usize,
) -> (
    [f64; WSPR_NUM_SYMBOLS],
    [f64; WSPR_NUM_SYMBOLS],
    [f64; WSPR_NUM_SYMBOLS],
) {
    let mut symbol_values = [0.0f64; WSPR_NUM_SYMBOLS];
    let mut winners = [0.0f64; WSPR_NUM_SYMBOLS];
    let mut losers = [0.0f64; WSPR_NUM_SYMBOLS];
    for i in 0..WSPR_NUM_SYMBOLS {
        let v0 = evidence[i][0];
        let v1 = evidence[i][1];
        symbol_values[i] = v1 - v0;
        winners[i] = v0.max(v1);
        losers[i] = v0.min(v1);
    }

    let mut amplitude = [0.0f64; WSPR_NUM_SYMBOLS];
    let mut noise_stddev = [0.0f64; WSPR_NUM_SYMBOLS];
    for i in 0..WSPR_NUM_SYMBOLS {
        let lo = i.saturating_sub(window_half_width);
        let hi = (i + window_half_width).min(WSPR_NUM_SYMBOLS - 1);
        let window_n = (hi - lo + 1) as f64;

        let win_winmean = winners[lo..=hi].iter().sum::<f64>() / window_n;
        let win_losemean = losers[lo..=hi].iter().sum::<f64>() / window_n;
        amplitude[i] = (win_winmean - win_losemean).max(1e-9);

        // A `Vec` here (not a fixed-size stack array) deliberately --
        // `window_half_width` is a runtime parameter (diagnostics sweep
        // it directly), so a stack array sized off the fixed public
        // constant would silently overflow for any larger sweep value.
        let mut clean_samples = Vec::with_capacity(2 * (hi - lo + 1));
        for pair in &impossible_tone_evidence[lo..=hi] {
            clean_samples.push(pair[0]);
            clean_samples.push(pair[1]);
        }
        let clean_n = clean_samples.len();
        let clean_mean = clean_samples.iter().sum::<f64>() / (clean_n as f64);
        let clean_var = clean_samples
            .iter()
            .map(|x| (x - clean_mean) * (x - clean_mean))
            .sum::<f64>()
            / (clean_n as f64);
        noise_stddev[i] = clean_var.sqrt().max(1e-9);
    }

    (symbol_values, amplitude, noise_stddev)
}

/// `evidence_to_symbol_values()` plus de-interleaving plus the
/// confidence-gated decoder -- the function real callers (a future
/// `digital_decoder.rs` integration included) should actually use to go
/// from raw per-symbol evidence to a decode attempt.
// [@ANCHOR: decode_from_symbol_evidence]
pub fn decode_from_symbol_evidence(
    evidence: &[[f64; 2]; WSPR_NUM_SYMBOLS],
    max_cycles: u64,
    min_acceptable_metric: f64,
) -> Result<u128, ConfidenceGateError> {
    let (symbol_values, amplitude, noise_stddev) = evidence_to_symbol_values(evidence);
    let channel_bit_values = deinterleave_symbol_values(&symbol_values);
    let channel_amplitude = deinterleave_symbol_values(&amplitude);
    let channel_noise_stddev = deinterleave_symbol_values(&noise_stddev);
    sequential_decode_with_confidence_gate(
        &channel_bit_values,
        &channel_amplitude,
        &channel_noise_stddev,
        max_cycles,
        min_acceptable_metric,
    )
}

/// End-to-end: search `samples` for the best (frequency, timing) sync
/// candidate in the given search ranges (rejecting any candidate below
/// `min_sync_score` -- pass `MIN_SYNC_SCORE` for the documented,
/// measured default), extract its symbol evidence, and attempt a
/// decode. Returns `None` if `samples` was too short for `find_sync()`
/// to evaluate even one candidate, OR if no candidate cleared `min_
/// sync_score` -- both real "no signal found" outcomes, not
/// distinguished from each other here. A real decode failure past that
/// point (gave up, or a low-confidence reject) still returns
/// `Some((base_hz, Err(...)))`, not `None` -- "no signal found in this
/// audio" and "found a signal but couldn't decode it" are different,
/// real outcomes a caller may want to distinguish.
///
/// The returned `base_hz` is `find_sync()`'s own detected audio
/// frequency of the signal within `[freq_lo_hz, freq_hi_hz]` -- surfaced
/// (not just consumed internally to compute symbol evidence) because
/// `AUTO_TUNE_AND_MODE_DETECTION.md`'s own "auto tune" needs exactly
/// this: the caller already knows what dial frequency the rig sat at
/// while these samples were captured, so `base_hz` minus WSPR's own
/// conventional passband-center reference (1500Hz, the frequency every
/// synthetic fixture in this file already encodes at) gives the real
/// tuning correction needed to center a detected signal. Returned even
/// on a decode failure (`Err`), since a caller may still want to know
/// where a low-confidence signal was found.
#[allow(clippy::too_many_arguments)] // Each parameter is an independent, real search/decode tuning knob -- see the doc comments on find_sync()/decode_from_symbol_evidence() for what each one means; bundling them into a struct would just move the same count, not reduce it.
                                     // [@ANCHOR: sync_search_and_decode]
pub fn sync_search_and_decode(
    samples: &[i16],
    sample_rate: u32,
    freq_lo_hz: f64,
    freq_hi_hz: f64,
    max_start_sample: usize,
    min_sync_score: f64,
    max_cycles: u64,
    min_acceptable_metric: f64,
) -> Option<(f64, Result<u128, ConfidenceGateError>)> {
    let sync = find_sync(
        samples,
        sample_rate,
        freq_lo_hz,
        freq_hi_hz,
        max_start_sample,
        min_sync_score,
    )?;
    let evidence = extract_symbol_evidence(samples, sample_rate, sync.base_hz, sync.start_sample)?;
    Some((
        sync.base_hz,
        decode_from_symbol_evidence(&evidence, max_cycles, min_acceptable_metric),
    ))
}

/// What `sync_search_and_decode_message()` returns for a failure --
/// `ConfidenceGateError`'s own two variants, plus a real, distinct third
/// outcome `ConfidenceGateError` alone can't represent: the decoder
/// reached a confident (metric-accepted) bit pattern, but that bit
/// pattern still doesn't unpack into a valid Type-1 message (`wspr.rs`'s
/// own `unpack_wspr_message()` returned `None`) -- a real "confident in
/// something that isn't a real encodable message" outcome, not the same
/// as either a low-confidence reject or a search give-up.
// [@ANCHOR: wspr_sync_wspr_message_error_enum]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WsprMessageError {
    GaveUp { cycles: u64 },
    LowConfidence { bits: u128, metric: f64 },
    UnpackFailed { bits: u128 },
}

impl From<ConfidenceGateError> for WsprMessageError {
    // [@ANCHOR: WsprMessageError::from]
    fn from(e: ConfidenceGateError) -> Self {
        match e {
            ConfidenceGateError::GaveUp { cycles } => WsprMessageError::GaveUp { cycles },
            ConfidenceGateError::LowConfidence { bits, metric } => {
                WsprMessageError::LowConfidence { bits, metric }
            }
        }
    }
}

/// `sync_search_and_decode()` plus `wspr.rs`'s own `unpack_wspr_
/// message()` -- the real end-to-end entry point this build order's
/// step 4 exists for: raw audio in, a human-readable `(callsign, grid4,
/// power_dbm, base_hz)` out, or a real, distinguishable failure reason.
/// The function a future `digital_decoder.rs` integration (step 5)
/// should actually call. `base_hz` is `sync_search_and_decode()`'s own
/// detected audio frequency -- see that function's doc comment for why
/// it's surfaced (`AUTO_TUNE_AND_MODE_DETECTION.md`'s real tuning-
/// correction use).
#[allow(clippy::too_many_arguments)] // Same reasoning as sync_search_and_decode()'s own allow -- see its doc comment.
                                     // [@ANCHOR: sync_search_and_decode_message]
pub fn sync_search_and_decode_message(
    samples: &[i16],
    sample_rate: u32,
    freq_lo_hz: f64,
    freq_hi_hz: f64,
    max_start_sample: usize,
    min_sync_score: f64,
    max_cycles: u64,
    min_acceptable_metric: f64,
) -> Option<Result<(String, String, i32, f64), WsprMessageError>> {
    let (base_hz, result) = sync_search_and_decode(
        samples,
        sample_rate,
        freq_lo_hz,
        freq_hi_hz,
        max_start_sample,
        min_sync_score,
        max_cycles,
        min_acceptable_metric,
    )?;
    Some(match result {
        Ok(bits) => crate::wspr::unpack_wspr_message(bits)
            .map(|(callsign, grid, power_dbm)| (callsign, grid, power_dbm, base_hz))
            .ok_or(WsprMessageError::UnpackFailed { bits }),
        Err(e) => Err(e.into()),
    })
}

/// One message `decode_band()` pulled out of a crowded capture: the
/// decoded Type-1 fields and the audio frequency its lowest tone sat at.
// [@ANCHOR: wspr_sync_band_message_struct]
#[derive(Debug, Clone, PartialEq)]
pub struct BandMessage {
    pub callsign: String,
    pub grid: String,
    pub power_dbm: i32,
    pub base_hz: f64,
    /// Signal-to-noise ratio in dB in a 2500 Hz bandwidth (WSPR's reporting convention), rounded; `None` when it could not be measured.
    pub snr_db: Option<i32>,
}

/// Half-width, in Hz, of the frequency stretch `decode_band()` rules out
/// around each signal it has found (a WSPR signal's four tones span
/// about 4.4 Hz above its base frequency).
const BAND_GUARD_HZ: f64 = 6.0;

/// Decodes every WSPR transmission in `[freq_lo_hz, freq_hi_hz]` of one
/// capture, not just the strongest: the strongest signal is found with
/// `sync_search_and_decode_message()`, its frequency stretch (plus
/// `BAND_GUARD_HZ` each side) is cut out of the search range, and the
/// remaining sub-ranges are searched the same way, until none holds a
/// sync. Only successful decodes are returned, sorted by frequency.
/// Signals closer together than the guard are not separated (the
/// weaker is lost); it does not subtract signals, so two on the same
/// frequency at different times are not both found.
// [@ANCHOR: decode_band]
#[allow(clippy::too_many_arguments)] // Same knobs as sync_search_and_decode_message().
pub fn decode_band(
    samples: &[i16],
    sample_rate: u32,
    freq_lo_hz: f64,
    freq_hi_hz: f64,
    max_start_sample: usize,
    min_sync_score: f64,
    max_cycles: u64,
    min_acceptable_metric: f64,
) -> Vec<BandMessage> {
    let mut found = Vec::new();
    let mut ranges = vec![(freq_lo_hz, freq_hi_hz)];
    while let Some((lo, hi)) = ranges.pop() {
        let Some(result) = sync_search_and_decode_message(
            samples,
            sample_rate,
            lo,
            hi,
            max_start_sample,
            min_sync_score,
            max_cycles,
            min_acceptable_metric,
        ) else {
            continue;
        };
        let base_hz = match result {
            Ok((callsign, grid, power_dbm, base_hz)) => {
                let snr_db = band_message_snr_db(
                    samples,
                    sample_rate,
                    base_hz,
                    max_start_sample,
                    &callsign,
                    &grid,
                    power_dbm,
                );
                found.push(BandMessage {
                    callsign,
                    grid,
                    power_dbm,
                    base_hz,
                    snr_db,
                });
                base_hz
            }
            Err(_) => {
                // A sync was found but did not decode: still cut it out so the
                // search moves on. find_sync()'s frequency is not surfaced on
                // failure here, so retry the sync alone for it.
                match find_sync(
                    samples,
                    sample_rate,
                    lo,
                    hi,
                    max_start_sample,
                    min_sync_score,
                ) {
                    Some(sync) => sync.base_hz,
                    None => continue,
                }
            }
        };
        ranges.push((lo, base_hz - BAND_GUARD_HZ));
        ranges.push((base_hz + BAND_GUARD_HZ, hi));
    }
    found.sort_by(|a, b| a.base_hz.total_cmp(&b.base_hz));
    found
}

/// Signal-to-noise ratio, in dB over a 2500 Hz bandwidth (the figure WSPR
/// spots report), of a signal already decoded: the message's own 162
/// symbols are known, so the tone power at the transmitted tone, less the
/// noise power in the other three tone bins, is the signal, and the mean
/// noise power per 1.4648 Hz bin is scaled up to 2500 Hz. Rounded to a
/// whole dB. `None` when the buffer is too short, `base_hz` is out of
/// range, or the signal is not above the noise.
// [@ANCHOR: estimate_snr_db]
pub fn estimate_snr_db(
    samples: &[i16],
    sample_rate: u32,
    base_hz: f64,
    start_sample: usize,
    symbols: &[u8],
) -> Option<i32> {
    if symbols.len() != WSPR_NUM_SYMBOLS {
        return None;
    }
    let mags = extract_all_four_tone_magnitudes(samples, sample_rate, base_hz, start_sample)?;
    let (mut sig, mut noise) = (0.0f64, 0.0f64);
    for (i, &tone) in symbols.iter().enumerate() {
        let tone = tone as usize;
        if tone > 3 {
            return None;
        }
        for (t, m) in mags[i].iter().enumerate() {
            if t == tone {
                sig += m * m;
            } else {
                noise += m * m;
            }
        }
    }
    let n = WSPR_NUM_SYMBOLS as f64;
    let noise_per_bin = noise / (3.0 * n);
    let signal = sig / n - noise_per_bin;
    if !(noise_per_bin > 0.0 && signal > 0.0) {
        return None;
    }
    let db = 10.0 * (signal / (noise_per_bin * 2500.0 / WSPR_SYMBOL_RATE_HZ)).log10();
    Some(db.round() as i32)
}

// [@ANCHOR: band_message_snr_db]
/// SNR for one decoded message: finds its start time with a narrow sync search around `base_hz`.
fn band_message_snr_db(
    samples: &[i16],
    sample_rate: u32,
    base_hz: f64,
    max_start_sample: usize,
    callsign: &str,
    grid: &str,
    power_dbm: i32,
) -> Option<i32> {
    let sync = find_sync(
        samples,
        sample_rate,
        base_hz - 1.0,
        base_hz + 1.0,
        max_start_sample,
        f64::NEG_INFINITY,
    )?;
    let symbols = crate::wspr::wspr_encode_symbols(callsign, grid, power_dbm)?;
    estimate_snr_db(samples, sample_rate, base_hz, sync.start_sample, &symbols)
}

/// The messages of one capture as the JSON list `ham.wspr.spot.ingest_spots`
/// takes: one object per message with `tx_call`, `tx_grid`, `snr_db`,
/// `power_dbm`, `freq_hz` (the receiver's `dial_hz` plus the audio
/// frequency, rounded) and `heard_at` (the slot start, an ISO 8601 UTC
/// time on an even minute, given by the caller). Messages whose SNR could
/// not be measured are left out, as the server requires an integer.
// [@ANCHOR: spots_json]
pub fn spots_json(messages: &[BandMessage], dial_hz: u64, heard_at: &str) -> String {
    let mut out = String::from("[");
    let mut first = true;
    for m in messages {
        let Some(snr) = m.snr_db else { continue };
        if !first {
            out.push(',');
        }
        first = false;
        out.push_str(&format!(
            "{{\"tx_call\":\"{}\",\"tx_grid\":\"{}\",\"snr_db\":{},\"power_dbm\":{},\"freq_hz\":{},\"heard_at\":\"{}\"}}",
            m.callsign,
            m.grid,
            snr,
            m.power_dbm,
            dial_hz + m.base_hz.round() as u64,
            heard_at.replace(['\\', '"'], ""),
        ));
    }
    out.push(']');
    out
}

#[cfg(test)]
mod tests {
    // Tests [@ANCHOR: wspr_sync_sync_result_struct]
    // Tests [@ANCHOR: wspr_sync_wspr_message_error_enum]
    use super::*;
    use crate::wspr::{
        add_awgn, pack_call, pack_grid4_power, unpack_wspr_message, wspr_encode_audio,
        wspr_encode_symbols, wspr_modulate,
    };
    use crate::wspr_decode::WSPR_DECODABLE_INPUT_BITS;

    /// Independently reconstructs the first `WSPR_DECODABLE_INPUT_BITS`
    /// real info bits `wspr_encode_symbols()` transmits -- same
    /// construction as `wspr_decode.rs`'s own private test helper of the
    /// same name (deliberately duplicated, not shared, same reasoning as
    /// that module's own duplicated noise generator: keeping this
    /// module's own tests independently correct rather than trusting
    /// another module's test-only code to stay in sync). Built directly
    /// from `data`'s own MSB-first bit order (matching `convolutional_
    /// encode()`'s own bit-consumption order, i.e. the decoder's own
    /// trellis-depth order) rather than through `SYNC_VECTOR`/
    /// `interleave_permutation()` -- a much simpler, less error-prone
    /// path than re-deriving the same value by inverting the interleave.
    fn expected_decodable_bits(callsign: &str, grid4: &str, power_dbm: i32) -> u128 {
        let n = pack_call(callsign).unwrap();
        let m = pack_grid4_power(grid4, power_dbm).unwrap();
        let mut data = [0u8; 11];
        data[0] = ((n >> 20) & 0xFF) as u8;
        data[1] = ((n >> 12) & 0xFF) as u8;
        data[2] = ((n >> 4) & 0xFF) as u8;
        data[3] = (((n & 0x0F) << 4) + ((m >> 18) & 0x0F)) as u8;
        data[4] = ((m >> 10) & 0xFF) as u8;
        data[5] = ((m >> 2) & 0xFF) as u8;
        data[6] = ((m & 0x03) << 6) as u8;

        let mut bits: u128 = 0;
        for i in 0..WSPR_DECODABLE_INPUT_BITS {
            let byte = data[i / 8];
            let bit = (byte >> (7 - (i % 8))) & 1;
            if bit == 1 {
                bits |= 1u128 << i;
            }
        }
        bits
    }

    /// Isolates "did I get the tone-to-bit mapping right" from "did the
    /// search find the signal" (advisor-recommended first test, before
    /// any search loop): known frequency, known zero time offset, no
    /// noise. Confirms the sync statistic actually correlates with
    /// `SYNC_VECTOR`, and that the extracted (v0, v1) evidence recovers
    /// every real transmitted data bit exactly.
    #[test]
    // Tests [@ANCHOR: spectrum_matrix]
    // Tests [@ANCHOR: tone_magnitudes_from_matrix]
    // Tests [@ANCHOR: sync_statistic]
    // Tests [@ANCHOR: sync_pattern]
    // Tests [@ANCHOR: cosine_score]
    // Tests [@ANCHOR: extract_symbol_evidence]
    // Tests [@ANCHOR: extract_all_four_tone_magnitudes]
    fn sync_statistic_and_tone_evidence_are_correct_at_a_known_clean_alignment() {
        let symbols = wspr_encode_symbols("K6BP", "CM87", 30).unwrap();
        let bin_hz = WSPR_SYMBOL_RATE_HZ;
        let sample_rate = 12000u32;
        // On the bin grid exactly, so base_bin/sub_bin_hz_offset are
        // trivial (0) -- isolates the mapping itself from interpolation.
        let base_bin = (1500.0 / bin_hz).round() as usize;
        let base_hz = (base_bin as f64) * bin_hz;
        let audio = wspr_modulate(&symbols, base_hz, sample_rate).unwrap();

        let evidence = extract_symbol_evidence(&audio, sample_rate, base_hz, 0)
            .expect("clean fixture must be long enough for a full window at offset 0");

        let spsym = samples_per_symbol(sample_rate);
        let mut planner = FftPlanner::<f64>::new();
        let fft = planner.plan_fft_forward(spsym);
        let mat = spectrum_matrix(
            &audio,
            sample_rate,
            fft.as_ref(),
            base_bin,
            base_bin + 3,
            0.0,
            0,
        )
        .unwrap();
        let tone_mags = tone_magnitudes_from_matrix(&mat, base_bin, base_bin);
        let tt = sync_statistic(&tone_mags);
        let pattern = sync_pattern();
        let score = cosine_score(&tt, &pattern);
        // A real, strong positive correlation close to the maximum
        // possible (1.0) -- not just "greater than zero," which a lucky
        // coincidence could satisfy.
        assert!(score > 0.9, "sync statistic should correlate strongly with SYNC_VECTOR at a known-correct alignment, got score={score}");

        for i in 0..WSPR_NUM_SYMBOLS {
            let expected_data_bit = (symbols[i] >> 1) & 1;
            let v0 = evidence[i][0];
            let v1 = evidence[i][1];
            let recovered_bit = if v1 > v0 { 1u8 } else { 0u8 };
            assert_eq!(
                recovered_bit, expected_data_bit,
                "symbol {i}: v0={v0} v1={v1}, expected data bit {expected_data_bit}"
            );
        }
    }

    /// The same mapping, but the true frequency deliberately does NOT
    /// land on an exact FFT bin -- proves the sub-bin down-conversion
    /// step (not exercised by the bin-aligned test above) is itself
    /// correct, not just the on-grid case.
    #[test]
    fn tone_evidence_is_correct_at_a_frequency_between_two_fft_bins() {
        let symbols = wspr_encode_symbols("W1AW", "FN31", 37).unwrap();
        let sample_rate = 12000u32;
        let base_hz = 1500.37; // deliberately off the ~1.4648Hz bin grid.
        let audio = wspr_modulate(&symbols, base_hz, sample_rate).unwrap();

        let evidence = extract_symbol_evidence(&audio, sample_rate, base_hz, 0).unwrap();
        for i in 0..WSPR_NUM_SYMBOLS {
            let expected_data_bit = (symbols[i] >> 1) & 1;
            let recovered_bit = if evidence[i][1] > evidence[i][0] {
                1u8
            } else {
                0u8
            };
            assert_eq!(
                recovered_bit, expected_data_bit,
                "symbol {i} at an off-grid frequency"
            );
        }
    }

    /// Per-Symbol Channel Model Redesign, step 4's own required test:
    /// proves the windowed local noise_stddev estimator actually DETECTS
    /// and localizes a deliberate noise burst injected only on symbols
    /// 50-110, rather than just reproducing the old global-average
    /// behavior with extra steps -- the real thing this redesign needs
    /// to prove, not just "it doesn't regress the existing passing
    /// cases." Tests the PRODUCTION estimator (`evidence_to_symbol_
    /// values_windowed()`, windowed winner/loser with summed variance --
    /// see that function's own caller doc comment for why this formula,
    /// not the clean-noise-reference one, is what shipped) directly on a
    /// synthetic `evidence` array (no real audio/FFT), so the noise
    /// injected is exact and fully controlled, isolating the windowing
    /// logic itself from any FFT-extraction noise. Burst region widened
    /// from an earlier 40-60 draft to 50-110 so it comfortably contains
    /// a full window at the real, empirically-chosen
    /// `CHANNEL_ESTIMATE_WINDOW_HALF_WIDTH=20`.
    #[test]
    // Tests [@ANCHOR: evidence_to_symbol_values_windowed]
    fn windowed_noise_estimate_detects_and_localizes_a_deliberate_noise_burst() {
        const BURST_START: usize = 50;
        const BURST_END: usize = 110; // inclusive
                                      // Both regions alternate two winner/loser gap widths symbol-to-
                                      // symbol, so each window has real, nonzero LOCAL variance for
                                      // the summed-variance formula to actually measure -- a constant
                                      // gap (even at a different level) would have zero local
                                      // variance and wouldn't exercise the estimator at all. Burst
                                      // gaps are ~33x wider than baseline gaps, a decisive, not
                                      // marginal, contrast.
        let mut evidence = [[0.0f64, 0.0f64]; WSPR_NUM_SYMBOLS];
        for (i, slot) in evidence.iter_mut().enumerate() {
            let in_burst = (BURST_START..=BURST_END).contains(&i);
            *slot = match (in_burst, i % 2 == 0) {
                (false, true) => [995.0, 1005.0],
                (false, false) => [998.0, 1002.0],
                (true, true) => [800.0, 1200.0],
                (true, false) => [900.0, 1100.0],
            };
        }

        let (_, _, noise_stddev) =
            evidence_to_symbol_values_windowed(&evidence, CHANNEL_ESTIMATE_WINDOW_HALF_WIDTH);

        // Deep inside the burst (a window fully contained in [50,110]
        // given the real window half-width), the estimator should report
        // a noise_stddev far above the baseline level.
        let mid_burst = (BURST_START + BURST_END) / 2;
        assert!(
            mid_burst >= BURST_START + CHANNEL_ESTIMATE_WINDOW_HALF_WIDTH
                && mid_burst + CHANNEL_ESTIMATE_WINDOW_HALF_WIDTH <= BURST_END,
            "test setup: mid_burst's own window must be fully inside the burst region"
        );
        assert!(
            noise_stddev[mid_burst] > 30.0,
            "expected the windowed estimator to detect the local noise burst at symbol {mid_burst}, \
             got noise_stddev={} (baseline level is ~2.1)",
            noise_stddev[mid_burst]
        );

        // Well outside the burst (this symbol's own window doesn't
        // overlap [50,110] at all), noise_stddev should stay near the
        // small baseline level, not be dragged up by the burst elsewhere.
        let quiet_symbol = 10;
        assert!(
            quiet_symbol + CHANNEL_ESTIMATE_WINDOW_HALF_WIDTH < BURST_START,
            "test setup: quiet_symbol's own window must not overlap the burst region at all"
        );
        assert!(
            noise_stddev[quiet_symbol] < 10.0,
            "expected the windowed estimator to stay near the baseline far from the burst, got \
             noise_stddev={} at symbol {quiet_symbol} (baseline level is ~2.1)",
            noise_stddev[quiet_symbol]
        );

        // The real point of this test: prove the WINDOWED estimate finds
        // something a GLOBAL (old-behavior) estimate washes out. A
        // window wide enough to cover the whole transmission reproduces
        // the old global-average behavior as a special case (see
        // `evidence_to_symbol_values()`'s own doc comment) -- confirm
        // its report at the same two positions shows far less contrast
        // than the windowed one, i.e. it genuinely blurs the localized
        // burst away into one shared number.
        let (_, _, global_noise_stddev) =
            evidence_to_symbol_values_windowed(&evidence, WSPR_NUM_SYMBOLS);
        let windowed_contrast = noise_stddev[mid_burst] / noise_stddev[quiet_symbol];
        let global_contrast = global_noise_stddev[mid_burst] / global_noise_stddev[quiet_symbol];
        assert!(
            windowed_contrast > global_contrast * 2.0,
            "windowed estimator should show far more contrast between the burst and quiet regions \
             than the old global-average behavior -- windowed_contrast={windowed_contrast:.2}, \
             global_contrast={global_contrast:.2} (global should be ~1.0, since it pools everything \
             into one shared value)"
        );
    }

    /// The actual search: a clean fixture at a frequency and start
    /// offset `find_sync()` is NOT told in advance (only a surrounding
    /// range), across a real multi-bin/multi-offset grid -- confirms
    /// the search itself (not just the mapping) finds the right answer.
    /// `find_sync()` before its block cache: every (start offset, sub-bin offset) pair
    /// recomputes its whole 162-block `spectrum_matrix()`. Kept as the reference the cached
    /// search must match exactly.
    fn find_sync_uncached_reference(
        samples: &[i16],
        sample_rate: u32,
        freq_lo_hz: f64,
        freq_hi_hz: f64,
        max_start_sample: usize,
        min_sync_score: f64,
    ) -> Option<SyncResult> {
        let bin_hz = WSPR_SYMBOL_RATE_HZ;
        let bin_lo = (freq_lo_hz / bin_hz).floor() as usize;
        let bin_hi = (freq_hi_hz / bin_hz).ceil() as usize + 3;
        let spsym = samples_per_symbol(sample_rate);
        let sub_bin_steps = 8usize;
        let time_step = (spsym / 8).max(1);
        let pattern = sync_pattern();
        let mut planner = FftPlanner::<f64>::new();
        let fft = planner.plan_fft_forward(spsym);
        let mut best: Option<SyncResult> = None;
        let mut start_sample = 0usize;
        loop {
            for sub in 0..sub_bin_steps {
                let sub_bin_hz_offset = (sub as f64) * bin_hz / (sub_bin_steps as f64);
                let Some(mat) = spectrum_matrix(
                    samples,
                    sample_rate,
                    fft.as_ref(),
                    bin_lo,
                    bin_hi,
                    sub_bin_hz_offset,
                    start_sample,
                ) else {
                    continue;
                };
                for base_bin in bin_lo..=(bin_hi - 3) {
                    let tone_mags = tone_magnitudes_from_matrix(&mat, bin_lo, base_bin);
                    let score = cosine_score(&sync_statistic(&tone_mags), &pattern);
                    if best.as_ref().is_none_or(|b| score > b.sync_score) {
                        best = Some(SyncResult {
                            base_hz: (base_bin as f64) * bin_hz + sub_bin_hz_offset,
                            start_sample,
                            sync_score: score,
                        });
                    }
                }
            }
            if start_sample >= max_start_sample {
                break;
            }
            start_sample = (start_sample + time_step).min(max_start_sample);
        }
        best.filter(|b| b.sync_score >= min_sync_score)
    }

    /// The block cache in `find_sync()` must not change its answer at all: same start offset,
    /// same frequency, and the same score to the bit, because each cached block is the same
    /// samples through the same down-conversion and transform. Covers a noisy signal, noise
    /// alone (with the score gate lowered so a best candidate is still returned), a final start
    /// offset clamped off the `time_step` grid, and a `max_start_sample` past the end of the
    /// audio, where both versions must skip the offsets that don't fit.
    // Tests [@ANCHOR: find_sync]
    #[test]
    fn find_sync_with_an_unbounded_max_start_returns_none_at_once_when_no_window_fits() {
        // Used to step through every start up to `max_start_sample` (about 2^64 / 1024 of them).
        let samples = vec![0i16; 1000];
        assert!(find_sync(&samples, 12000, 1400.0, 1600.0, usize::MAX, 0.0).is_none());
    }

    #[test]
    // Tests [@ANCHOR: find_sync]
    // Tests [@ANCHOR: block_spectrum]
    fn find_sync_matches_the_uncached_reference_search() {
        let sample_rate = 12000u32;
        let spsym = samples_per_symbol(sample_rate);
        let time_step = spsym / 8;
        let window = required_window_samples(sample_rate);

        let symbols = wspr_encode_symbols("K1ABC", "EM10", 23).unwrap();
        let mut signal = vec![0i16; 2 * time_step + 300];
        signal.extend(wspr_modulate(&symbols, 1502.7, sample_rate).unwrap());
        signal.extend(vec![0i16; 5 * time_step]);
        let noisy_signal = add_awgn(&signal, -8.0, 7);
        let noise_only = add_awgn(&vec![1000i16; signal.len()], -30.0, 11);

        // Off the time_step grid, so the last start offset is a clamped one.
        let clamped_max = signal.len() - window - 517;
        let past_the_end = signal.len() - window + 3 * time_step;
        for (label, audio, max_start, min_score) in [
            ("noisy signal", &noisy_signal, clamped_max, MIN_SYNC_SCORE),
            ("noise only", &noise_only, clamped_max, -1.0),
            (
                "noise only, gated",
                &noise_only,
                clamped_max,
                MIN_SYNC_SCORE,
            ),
            (
                "max start past the end",
                &noisy_signal,
                past_the_end,
                MIN_SYNC_SCORE,
            ),
        ] {
            let cached = find_sync(audio, sample_rate, 1480.0, 1520.0, max_start, min_score);
            let reference = find_sync_uncached_reference(
                audio,
                sample_rate,
                1480.0,
                1520.0,
                max_start,
                min_score,
            );
            assert_eq!(
                cached, reference,
                "{label}: cached search diverged from the reference"
            );
            if let (Some(c), Some(r)) = (cached, reference) {
                assert_eq!(
                    c.sync_score.to_bits(),
                    r.sync_score.to_bits(),
                    "{label}: score differs in its bits"
                );
            }
        }
        assert!(
            find_sync(
                &noisy_signal,
                sample_rate,
                1480.0,
                1520.0,
                clamped_max,
                MIN_SYNC_SCORE
            )
            .is_some(),
            "the noisy-signal case must actually find the signal, or it compares two Nones"
        );
    }

    #[test]
    // Tests [@ANCHOR: find_sync]
    fn find_sync_recovers_the_real_frequency_and_start_offset() {
        let symbols = wspr_encode_symbols("K6BP", "CM87", 30).unwrap();
        let sample_rate = 12000u32;
        let true_hz = 1503.2;
        let true_start_symbols_padding = 3; // symbols of silence before the real transmission
        let spsym = samples_per_symbol(sample_rate);

        let tx = wspr_modulate(&symbols, true_hz, sample_rate).unwrap();
        let mut audio = vec![0i16; true_start_symbols_padding * spsym];
        audio.extend_from_slice(&tx);
        audio.extend_from_slice(&[0i16; 4]); // trailing pad so a slightly-over-shot search window still fits.

        let sync = find_sync(
            &audio,
            sample_rate,
            1490.0,
            1510.0,
            5 * spsym,
            MIN_SYNC_SCORE,
        )
        .expect("a real, clean, in-band signal must be found");

        let bin_hz = WSPR_SYMBOL_RATE_HZ;
        assert!(
            (sync.base_hz - true_hz).abs() < bin_hz / 2.0,
            "recovered frequency {} too far from the real {true_hz}",
            sync.base_hz
        );
        let true_start_sample = true_start_symbols_padding * spsym;
        assert!(
            (sync.start_sample as i64 - true_start_sample as i64).unsigned_abs()
                <= (spsym / 8) as u64,
            "recovered start_sample {} too far from the real {true_start_sample}",
            sync.start_sample
        );
    }

    /// Advisor-flagged real gap, closed by measurement -- and the
    /// regression guard for two real bugs this test's own development
    /// caught before this module was ever committed.
    ///
    /// **Bug 1, in the original test methodology, not in `wspr_sync.rs`
    /// itself**: "pure noise" was first modeled as `noisy - clean`
    /// (subtracting a real transmission from its own `add_awgn()`
    /// output). That is NOT a valid "no real signal present" case: even
    /// though the per-sample residual is genuinely small and near-
    /// independent of `clean` in a simple correlation-coefficient sense,
    /// this module's own sync search is a coherent correlator
    /// integrating over all 162 symbols -- *exactly* the mechanism real
    /// WSPR decoding relies on to pull a real signal up from well below
    /// a naive noise floor. A residual this small can still carry a
    /// faint, genuinely coherent trace of the real signal it was
    /// subtracted from, and this search correctly (not erroneously)
    /// detects that trace -- confirmed directly: the identical noise
    /// buffer scored ~0.99 against the real `SYNC_VECTOR` pattern but
    /// only ~0.31 against an unrelated, arbitrary fixed ±1 pattern of
    /// the same length, ruling out generic search overfitting and
    /// pointing specifically at real leaked signal structure. Fixed
    /// here to noise with no mathematical relationship to any WSPR
    /// transmission at all (`add_awgn()` against a constant, non-signal
    /// reference, with that reference subtracted back out) -- genuinely
    /// independent across 5 different seeds, this scores at most ~0.29.
    ///
    /// **Bug 2, real, in `wspr_sync.rs` itself, found via the (flawed
    /// but still noise-like) case above before this fix**: the original
    /// scoring function normalized `tt` by `mean(|tt|)` (`weakmon`'s own
    /// approach) rather than its L2 norm. Since `pattern[i]` is always
    /// exactly ±1, that normalization makes the resulting score EXACTLY
    /// equal to its own theoretical maximum whenever every single
    /// `tt[i]` merely has the same SIGN as `pattern[i]` -- regardless of
    /// how large or small each `tt[i]`'s own magnitude is. The
    /// leaked-signal noise above hit exactly that degenerate case,
    /// `sequential_decode_with_confidence_gate()` then accepted the
    /// result as a confident, wrong decode -- a real silent-wrong-answer
    /// failure, this codebase's own fail-fast convention's whole reason
    /// to exist. Fixed by `cosine_score()`'s proper L2-normalized
    /// correlation coefficient (see its own doc comment), which is
    /// smoothly graded rather than saturating, and by `MIN_SYNC_SCORE`
    /// gating `find_sync()`/`sync_search_and_decode()` directly.
    ///
    /// This test locks in the fix for both, with the corrected
    /// (genuinely independent) noise methodology: `find_sync()` must
    /// reject it outright (`None`, via `MIN_SYNC_SCORE`), and even
    /// granting the raw search its own best-effort candidate below that
    /// gate, the full decode pipeline must not return a confident
    /// `Ok(..)` for it either -- two independent layers, not one.
    #[test]
    // Tests [@ANCHOR: WsprMessageError::from]
    fn find_sync_and_decode_correctly_reject_genuinely_independent_noise() {
        let symbols = wspr_encode_symbols("K6BP", "CM87", 30).unwrap();
        let sample_rate = 12000u32;
        let true_hz = 1503.2;
        let spsym = samples_per_symbol(sample_rate);

        let tx = wspr_modulate(&symbols, true_hz, sample_rate).unwrap();
        let mut clean_audio = vec![0i16; 3 * spsym];
        clean_audio.extend_from_slice(&tx);
        clean_audio.extend_from_slice(&[0i16; 4]);
        let signal_sync = find_sync(
            &clean_audio,
            sample_rate,
            1490.0,
            1510.0,
            5 * spsym,
            MIN_SYNC_SCORE,
        )
        .expect("the real signal must be found");

        // Genuinely independent noise: add_awgn() against a constant,
        // non-signal reference (nonzero so add_awgn()'s own signal_power
        // isn't degenerate zero), with that reference subtracted back
        // out -- no mathematical relationship to the real WSPR
        // transmission above, unlike `noisy - clean` (see this test's
        // own doc comment for why that distinction is the whole point).
        let reference = vec![10000i16; clean_audio.len()];
        let with_noise = add_awgn(&reference, 0.0, 99);
        let independent_noise: Vec<i16> = with_noise
            .iter()
            .zip(reference.iter())
            .map(|(&n, &r)| (n as i32 - r as i32) as i16)
            .collect();

        let gated = find_sync(
            &independent_noise,
            sample_rate,
            1490.0,
            1510.0,
            5 * spsym,
            MIN_SYNC_SCORE,
        );
        assert!(
            gated.is_none(),
            "find_sync() must reject genuinely independent noise via MIN_SYNC_SCORE, got {gated:?}"
        );

        // Second, independent layer: even granting the raw (ungated)
        // search its own best-effort candidate, the decode pipeline
        // must not confidently accept it either.
        let ungated = find_sync(
            &independent_noise,
            sample_rate,
            1490.0,
            1510.0,
            5 * spsym,
            f64::NEG_INFINITY,
        )
        .expect("the raw search always returns its own best-scoring candidate when ungated");
        assert!(
            ungated.sync_score < signal_sync.sync_score - 0.5,
            "a real signal's own sync_score ({}) should be well clear of independent noise's own \
             best-scoring false candidate ({})",
            signal_sync.sync_score,
            ungated.sync_score
        );
        let evidence = extract_symbol_evidence(
            &independent_noise,
            sample_rate,
            ungated.base_hz,
            ungated.start_sample,
        )
        .expect("the noise buffer is long enough for a full window at its own winning candidate");
        let decode_result = decode_from_symbol_evidence(
            &evidence,
            2_000_000,
            crate::wspr_decode::MIN_ACCEPTABLE_METRIC,
        );
        assert!(
            decode_result.is_err(),
            "independent noise with no real transmission must not decode as if it were a confident, \
             correct message, got {decode_result:?} (ungated={ungated:?})"
        );

        // Third, independent layer, at the real top-level entry point:
        // even ungated end to end, sync_search_and_decode_message() must
        // not surface a plausible-looking (callsign, grid, power)
        // message for pure noise -- whichever of ConfidenceGateError's
        // reasons or WsprMessageError::UnpackFailed actually catches it.
        let message_result = sync_search_and_decode_message(
            &independent_noise,
            sample_rate,
            1490.0,
            1510.0,
            5 * spsym,
            f64::NEG_INFINITY,
            2_000_000,
            crate::wspr_decode::MIN_ACCEPTABLE_METRIC,
        )
        .expect("the raw search always returns its own best-scoring candidate when ungated");
        // Measured, not assumed: for this exact noise realization, the
        // decoder's own confidence gate (LowConfidence) is the layer
        // that actually catches it, not unpack_wspr_message()'s power-
        // range check -- both layers exist as independent, real
        // defenses (see WsprMessageError::UnpackFailed's own doc
        // comment for why the power check is real, not redundant), this
        // particular case just didn't need the second one.
        assert!(
            matches!(message_result, Err(WsprMessageError::LowConfidence { .. })),
            "independent noise must be rejected by the confidence gate (carried through WsprMessageError::from), got {message_result:?}"
        );
    }

    #[test]
    // Tests [@ANCHOR: WsprMessageError::from]
    // Tests [@ANCHOR: wspr_sync_wspr_message_error_enum]
    fn confidence_gate_errors_convert_into_the_matching_message_errors() {
        use crate::wspr_decode::ConfidenceGateError;
        assert_eq!(
            WsprMessageError::from(ConfidenceGateError::GaveUp { cycles: 7 }),
            WsprMessageError::GaveUp { cycles: 7 }
        );
        assert_eq!(
            WsprMessageError::from(ConfidenceGateError::LowConfidence {
                bits: 5,
                metric: -1.5
            }),
            WsprMessageError::LowConfidence {
                bits: 5,
                metric: -1.5
            }
        );
        // The third outcome has no gate error behind it and is its own variant.
        assert_ne!(
            WsprMessageError::UnpackFailed { bits: 5 },
            WsprMessageError::from(ConfidenceGateError::LowConfidence {
                bits: 5,
                metric: 0.0
            })
        );
    }

    /// End-to-end: real search + real evidence extraction + real
    /// decode, on a clean fixture, recovers the exact original message
    /// -- the actual goal of this module, not just its own internal
    /// pieces in isolation.
    #[test]
    // Tests [@ANCHOR: sync_search_and_decode]
    // Tests [@ANCHOR: decode_from_symbol_evidence]
    fn sync_search_and_decode_recovers_the_exact_message_on_a_clean_signal() {
        let symbols = wspr_encode_symbols("K1ABC", "EM10", 23).unwrap();
        let sample_rate = 12000u32;
        let true_hz = 1497.6;
        let spsym = samples_per_symbol(sample_rate);
        let audio = wspr_modulate(&symbols, true_hz, sample_rate).unwrap();
        let mut padded = vec![0i16; 2 * spsym];
        padded.extend_from_slice(&audio);
        padded.extend_from_slice(&[0i16; 4]);

        let (base_hz, result) = sync_search_and_decode(
            &padded,
            sample_rate,
            1490.0,
            1505.0,
            4 * spsym,
            MIN_SYNC_SCORE,
            2_000_000,
            crate::wspr_decode::MIN_ACCEPTABLE_METRIC,
        )
        .expect("a real clean signal must be found");
        let decoded_bits = result.expect("a clean signal should decode with high confidence");

        let expected = expected_decodable_bits("K1ABC", "EM10", 23);
        assert_eq!(decoded_bits, expected);
        // The detected base_hz must track the real injected frequency
        // (true_hz above), not just decode correctly despite it --
        // AUTO_TUNE_AND_MODE_DETECTION.md's own tuning-correction use
        // needs this value to be accurate, not just present.
        assert!(
            (base_hz - true_hz).abs() < 1.0,
            "base_hz {base_hz} should be within 1Hz of the real injected {true_hz}"
        );
    }

    /// The same end-to-end path, but with real additive Gaussian noise
    /// injected at a moderate level (matching `wspr_decode.rs`'s own
    /// moderate-noise decoder test) -- confirms the search and evidence
    /// extraction still work when the signal isn't clean, not just that
    /// the decoder alone tolerates noise given a perfect sync hypothesis.
    #[test]
    fn sync_search_and_decode_recovers_the_message_at_moderate_noise() {
        let symbols = wspr_encode_symbols("K6BP", "CM87", 30).unwrap();
        let sample_rate = 12000u32;
        let true_hz = 1501.1;
        let spsym = samples_per_symbol(sample_rate);
        let clean = wspr_modulate(&symbols, true_hz, sample_rate).unwrap();
        let mut padded = vec![0i16; 2 * spsym];
        padded.extend_from_slice(&clean);
        padded.extend_from_slice(&[0i16; 4]);
        let noisy = add_awgn(&padded, -20.0, 7);

        let (base_hz, result) = sync_search_and_decode(
            &noisy,
            sample_rate,
            1490.0,
            1505.0,
            4 * spsym,
            MIN_SYNC_SCORE,
            2_000_000,
            crate::wspr_decode::MIN_ACCEPTABLE_METRIC,
        )
        .expect("a real, moderately noisy signal must still be found");
        let decoded_bits = result.expect("a moderately noisy signal should still decode");

        let expected = expected_decodable_bits("K6BP", "CM87", 30);
        assert_eq!(decoded_bits, expected);
        assert!(
            (base_hz - true_hz).abs() < 1.0,
            "base_hz {base_hz} should be within 1Hz of the real injected {true_hz}"
        );
    }

    /// The real, full pipeline this build order's step 4 exists for:
    /// raw (moderately noisy) audio in, the exact original human-
    /// readable message out -- not just the raw bitset the two tests
    /// above stop at.
    #[test]
    // Tests [@ANCHOR: sync_search_and_decode_message]
    fn sync_search_and_decode_message_recovers_the_exact_original_text() {
        let symbols = wspr_encode_symbols("K6BP", "CM87", 30).unwrap();
        let sample_rate = 12000u32;
        let true_hz = 1501.1;
        let spsym = samples_per_symbol(sample_rate);
        let clean = wspr_modulate(&symbols, true_hz, sample_rate).unwrap();
        let mut padded = vec![0i16; 2 * spsym];
        padded.extend_from_slice(&clean);
        padded.extend_from_slice(&[0i16; 4]);
        let noisy = add_awgn(&padded, -20.0, 7);

        let result = sync_search_and_decode_message(
            &noisy,
            sample_rate,
            1490.0,
            1505.0,
            4 * spsym,
            MIN_SYNC_SCORE,
            2_000_000,
            crate::wspr_decode::MIN_ACCEPTABLE_METRIC,
        )
        .expect("a real, moderately noisy signal must still be found");
        let (callsign, grid, power, base_hz) =
            result.expect("a moderately noisy signal should still decode to a valid message");

        assert_eq!(
            (callsign, grid, power),
            ("K6BP".to_string(), "CM87".to_string(), 30)
        );
        assert!(
            (base_hz - true_hz).abs() < 1.0,
            "base_hz {base_hz} should be within 1Hz of the real injected {true_hz}"
        );
    }

    /// The isolating test `decimate_4x_box_average()`'s own doc comment
    /// calls for: separates "does the decimator work" from "does the
    /// real-time pipeline's slot logic work" (a future
    /// `hams_local_relay` change, tested there, not here) -- a real
    /// WSPR fixture synthesized at 48kHz (this daemon's own real mic
    /// rate), decimated to 12kHz, must still decode correctly through
    /// this crate's already-tested 12kHz path.
    #[test]
    fn decimate_then_sync_search_and_decode_message_recovers_the_message_from_48khz_audio() {
        let symbols = wspr_encode_symbols("K6BP", "CM87", 30).unwrap();
        let sample_rate_48k = 48000u32;
        let true_hz = 1501.1;
        let audio_48k = wspr_modulate(&symbols, true_hz, sample_rate_48k).unwrap();

        // Pad in the 48kHz domain, in multiples of 4, so decimation
        // lands on clean 12kHz-domain boundaries.
        let pad_symbols_48k = 2 * samples_per_symbol(sample_rate_48k);
        let mut padded_48k = vec![0i16; pad_symbols_48k];
        padded_48k.extend_from_slice(&audio_48k);
        padded_48k.extend_from_slice(&[0i16; 16]);

        let decimated_12k = decimate_4x_box_average(&padded_48k);
        let sample_rate_12k = 12000u32;
        let spsym_12k = samples_per_symbol(sample_rate_12k);

        let result = sync_search_and_decode_message(
            &decimated_12k,
            sample_rate_12k,
            1490.0,
            1505.0,
            4 * spsym_12k,
            MIN_SYNC_SCORE,
            2_000_000,
            crate::wspr_decode::MIN_ACCEPTABLE_METRIC,
        )
        .expect("a real, clean 48kHz-synthesized-then-decimated signal must be found");
        let (callsign, grid, power, _base_hz) =
            result.expect("a decimated clean signal should decode to a valid message");

        assert_eq!(
            (callsign, grid, power),
            ("K6BP".to_string(), "CM87".to_string(), 30)
        );
    }

    /// Diagnostic, not a correctness assertion: measures how much
    /// `find_sync()`'s own search cost changes between a correct
    /// `max_start_sample` (`buffer_len - required_window_samples()`) and
    /// the bug `digital_decoder.rs`'s real pipeline wiring shipped with
    /// (`buffer_len - 1`), on a buffer the size a real ~125s WSPR
    /// accumulation window produces. Run manually with `--ignored
    /// --nocapture` -- see this module's own doc comment on
    /// `required_window_samples()` for why this matters.
    #[test]
    #[ignore]
    fn diagnostic_max_start_sample_cost_comparison() {
        let sample_rate = 12000u32;
        let buffer_len = 125 * sample_rate as usize; // ~125s, matching a real accumulation window.
        let samples = vec![0i16; buffer_len];
        let correct_max_start = buffer_len.saturating_sub(required_window_samples(sample_rate));
        let buggy_max_start = buffer_len.saturating_sub(1);

        let t0 = std::time::Instant::now();
        let _ = find_sync(
            &samples,
            sample_rate,
            1400.0,
            1600.0,
            correct_max_start,
            MIN_SYNC_SCORE,
        );
        let correct_elapsed = t0.elapsed();

        let t1 = std::time::Instant::now();
        let _ = find_sync(
            &samples,
            sample_rate,
            1400.0,
            1600.0,
            buggy_max_start,
            MIN_SYNC_SCORE,
        );
        let buggy_elapsed = t1.elapsed();

        println!(
            "correct max_start_sample={correct_max_start} took {correct_elapsed:?}; \
             buggy max_start_sample={buggy_max_start} took {buggy_elapsed:?}"
        );
    }

    /// Diagnostic: sizes step 6's own noise-ladder sweep (this file's
    /// own end-to-end decoder vs. the real `wsprd` reference decoder's
    /// already-recorded -30/-34.5dB boundary, `WSPR_DECODE_IMPLEMENTATION_
    /// PLAN.md`'s own step 6 notes) by timing one full-band (1400-1600Hz,
    /// the same band `digital_decoder.rs`'s real pipeline searches, not
    /// a narrowed one) decode on a fixture padded with a realistic
    /// amount of search room -- a bare 110.6s transmission has only one
    /// valid start offset, which would make the sweep's own timing an
    /// unrealistically optimistic stand-in for the live buffer.
    #[test]
    #[ignore]
    fn diagnostic_full_band_decode_timing_with_realistic_padding() {
        let sample_rate = 12000u32;
        let clean = wspr_encode_audio("K6BP", "CM87", 30, 1500.0, sample_rate).unwrap();
        let noisy = add_awgn(&clean, -25.0, 1);
        let pad = 5 * sample_rate as usize; // ~5s each side, matching digital_decoder.rs's own real slot-boundary tail retention.
        let mut padded = vec![0i16; pad];
        padded.extend_from_slice(&noisy);
        padded.extend(vec![0i16; pad]);

        let max_start_sample = padded
            .len()
            .saturating_sub(required_window_samples(sample_rate));
        let t0 = std::time::Instant::now();
        let result = sync_search_and_decode_message(
            &padded,
            sample_rate,
            1400.0,
            1600.0,
            max_start_sample,
            MIN_SYNC_SCORE,
            2_000_000,
            crate::wspr_decode::MIN_ACCEPTABLE_METRIC,
        );
        let elapsed = t0.elapsed();
        println!(
            "full-band decode on a {}-sample buffer (max_start_sample={max_start_sample}) took {elapsed:?}, result={result:?}",
            padded.len()
        );
    }

    /// Step 6 of `WSPR_DECODE_IMPLEMENTATION_PLAN.md`'s own build order:
    /// real verification, not just "it compiles" -- sweeps this crate's
    /// own end-to-end decoder (`sync_search_and_decode_message()`, full
    /// 1400-1600Hz band, realistic search-window padding, exactly the
    /// path `digital_decoder.rs`'s live pipeline runs) across the same
    /// AWGN noise ladder whose SNR levels already carry a recorded real
    /// `wsprd` reference-decoder boundary (`WSPR_DECODE_IMPLEMENTATION_
    /// PLAN.md`'s own table: decodes correctly through -32.5dB,
    /// seed-dependent -33.0 to -34.0dB, fails at -34.5dB and below).
    /// This is the comparison the doc's own "what this document
    /// deliberately does not claim" section flags as open: whether the
    /// independently-written sequential decoder + sync search silently
    /// underperforms the battle-tested reference rather than failing
    /// loudly. Three-way classification per fixture, not just
    /// decode-or-not -- `wsprd`'s own recorded property is that it
    /// "either decoded to the exact correct message or produced no
    /// decode at all -- never a wrong message," and that is exactly
    /// the property this decoder's own three independent gates
    /// (`MIN_SYNC_SCORE`, the decoder's confidence gate,
    /// `unpack_grid4_power()`'s range validation) exist to provide, so
    /// a wrong-message result here is a hard test failure, not just a
    /// data point -- while a no-decode at low SNR is an expected,
    /// non-failing outcome given a real, honestly-scoped decoder isn't
    /// guaranteed to match a reference implementation's every last
    /// dB of sensitivity.
    ///
    /// Real, deliberate limit on what this closes (see this module's
    /// own `WSPR_DECODE_IMPLEMENTATION_PLAN.md` step 6 notes): AWGN is
    /// synthetic noise on an otherwise-clean signal, not a genuine
    /// off-air capture -- this does not exercise real frequency drift,
    /// non-Gaussian real-world noise, or the adjacent-transmission
    /// false-sync risk this module's own doc comment carries forward
    /// as still unaddressed. This closes the "does our own decoder's
    /// accuracy hold up against the reference" half of step 6, not the
    /// "does it work on real captures" half.
    ///
    /// ~10-11 minutes at `--release` (8 SNR levels x 5 seeds x ~16s
    /// each, per `diagnostic_full_band_decode_timing_with_realistic_
    /// padding`'s own measurement) -- run manually with `--ignored
    /// --nocapture`.
    #[test]
    #[ignore]
    fn own_decoder_noise_ladder_matches_the_recorded_wsprd_reference_boundary() {
        let sample_rate = 12000u32;
        let clean = wspr_encode_audio("K6BP", "CM87", 30, 1500.0, sample_rate).unwrap();
        let pad = 5 * sample_rate as usize;

        #[derive(Debug, PartialEq)]
        enum Outcome {
            Correct,
            NoDecode,
            WrongMessage(String, String, i32),
        }

        // Spans wsprd's own recorded boundary (decodes through -32.5,
        // seed-dependent -33.0 to -34.0, fails at -34.5) plus one easy
        // reference point and one point past the known failure floor.
        let snr_levels = [
            -20.0, -30.0, -31.5, -32.5, -33.0, -33.5, -34.0, -34.5, -36.0,
        ];
        let seeds = [1u64, 2, 3, 4, 5];

        let mut table = Vec::new();
        let mut any_wrong = false;
        for &snr_db in &snr_levels {
            let mut correct = 0;
            let mut no_decode = 0;
            for &seed in &seeds {
                let noisy = add_awgn(&clean, snr_db, seed);
                let mut padded = vec![0i16; pad];
                padded.extend_from_slice(&noisy);
                padded.extend(vec![0i16; pad]);
                let max_start_sample = padded
                    .len()
                    .saturating_sub(required_window_samples(sample_rate));

                let result = sync_search_and_decode_message(
                    &padded,
                    sample_rate,
                    1400.0,
                    1600.0,
                    max_start_sample,
                    MIN_SYNC_SCORE,
                    2_000_000,
                    crate::wspr_decode::MIN_ACCEPTABLE_METRIC,
                );
                let outcome = match result {
                    Some(Ok((callsign, grid, power, _base_hz)))
                        if callsign == "K6BP" && grid == "CM87" && power == 30 =>
                    {
                        Outcome::Correct
                    }
                    Some(Ok((callsign, grid, power, _base_hz))) => {
                        Outcome::WrongMessage(callsign, grid, power)
                    }
                    Some(Err(_)) | None => Outcome::NoDecode,
                };
                match outcome {
                    Outcome::Correct => correct += 1,
                    Outcome::NoDecode => no_decode += 1,
                    Outcome::WrongMessage(ref c, ref g, p) => {
                        any_wrong = true;
                        println!("WRONG MESSAGE at {snr_db}dB seed={seed}: got ({c}, {g}, {p}), expected (K6BP, CM87, 30)");
                    }
                }
            }
            table.push((
                snr_db,
                correct,
                no_decode,
                seeds.len() - correct - no_decode,
            ));
        }

        println!("SNR(dB) | correct | no-decode | wrong");
        for (snr_db, correct, no_decode, wrong) in &table {
            println!("{snr_db:>7} | {correct:>7} | {no_decode:>9} | {wrong:>5}");
        }

        assert!(!any_wrong, "own decoder must never produce a confident wrong message, same property wsprd's own recorded ladder has");
    }

    /// Diagnostic: isolates candidate cause 1 (`find_sync()`'s own coarse
    /// discrete search grid) from candidates 2/3 (amplitude/noise_stddev
    /// calibration, decoder metric/budget tuning) for the ~2.5-4dB
    /// sensitivity gap `own_decoder_noise_ladder_matches_the_recorded_
    /// wsprd_reference_boundary` measured against the real `wsprd`
    /// reference. Bypasses `find_sync()` entirely -- calls `extract_
    /// symbol_evidence()` directly with the exact, hand-known `base_hz`/
    /// `start_sample` the fixture was built at (no search, no discrete-grid
    /// quantization error possible) -- then runs the same decode path
    /// (`decode_from_symbol_evidence()`) the full pipeline uses. If this
    /// sensitivity boundary is close to `wsprd`'s own (through -32.5dB, not
    /// falling off at -30dB the way the full search does), the sync
    /// search's own coarse grid is the dominant cause of the gap and
    /// candidates 2/3 are not the story; if this ALSO falls off around
    /// -30/-31.5dB, the gap is downstream of sync (calibration or decoder
    /// tuning), and `find_sync()` itself is not the problem to fix first.
    #[test]
    #[ignore]
    fn own_decoder_noise_ladder_with_exact_known_sync_isolates_the_sensitivity_gap_cause() {
        let sample_rate = 12000u32;
        let clean = wspr_encode_audio("K6BP", "CM87", 30, 1500.0, sample_rate).unwrap();
        let true_base_hz = 1500.0;
        let true_start_sample = 0usize; // no padding -- exact alignment is hand-known, not searched for.

        let snr_levels = [
            -20.0, -30.0, -31.5, -32.5, -33.0, -33.5, -34.0, -34.5, -36.0,
        ];
        let seeds = [1u64, 2, 3, 4, 5];

        let mut table = Vec::new();
        let mut any_wrong = false;
        for &snr_db in &snr_levels {
            let mut correct = 0;
            let mut no_decode = 0;
            for &seed in &seeds {
                let noisy = add_awgn(&clean, snr_db, seed);
                let evidence =
                    extract_symbol_evidence(&noisy, sample_rate, true_base_hz, true_start_sample)
                        .expect(
                        "exact-known alignment on a fixture this long must always yield evidence",
                    );
                let result = decode_from_symbol_evidence(
                    &evidence,
                    2_000_000,
                    crate::wspr_decode::MIN_ACCEPTABLE_METRIC,
                )
                .ok()
                .and_then(unpack_wspr_message);
                match result {
                    Some((callsign, grid, power))
                        if callsign == "K6BP" && grid == "CM87" && power == 30 =>
                    {
                        correct += 1
                    }
                    Some((callsign, grid, power)) => {
                        any_wrong = true;
                        println!("WRONG MESSAGE at {snr_db}dB seed={seed}: got ({callsign}, {grid}, {power}), expected (K6BP, CM87, 30)");
                    }
                    None => no_decode += 1,
                }
            }
            table.push((
                snr_db,
                correct,
                no_decode,
                seeds.len() - correct - no_decode,
            ));
        }

        println!("exact-known-sync SNR(dB) | correct | no-decode | wrong");
        for (snr_db, correct, no_decode, wrong) in &table {
            println!("{snr_db:>7} | {correct:>7} | {no_decode:>9} | {wrong:>5}");
        }

        assert!(
            !any_wrong,
            "own decoder must never produce a confident wrong message even with exact known sync"
        );
    }

    /// Diagnostic: fast K (window half-width) sweep at just the two
    /// rungs right past the ladder's own real failure boundary (-30,
    /// -31.5dB), exact known sync (bypasses `find_sync()` for speed and
    /// to isolate the channel-model variable alone, same rationale as
    /// `own_decoder_noise_ladder_with_exact_known_sync_isolates_the_
    /// sensitivity_gap_cause` above), more seeds than the full ladder
    /// (statistical power is cheap at just 2 SNR levels). Written after
    /// `CHANNEL_ESTIMATE_WINDOW_HALF_WIDTH=8`'s own full-ladder run
    /// (`own_decoder_noise_ladder_matches_the_recorded_wsprd_reference_
    /// boundary`, `hams_open` commit pending) came back 0/5 at -30dB and
    /// below -- NOT better than the pre-redesign baseline (which got 1/5
    /// at -30dB), and arguably slightly worse. This sweeps a real range
    /// of K values (both narrower AND wider than 8) to check whether a
    /// different window size does better, before concluding the windowed
    /// approach itself doesn't help at this specific failure mode.
    #[test]
    #[ignore]
    fn diagnostic_window_half_width_sweep_at_the_failure_boundary() {
        let sample_rate = 12000u32;
        let clean = wspr_encode_audio("K6BP", "CM87", 30, 1500.0, sample_rate).unwrap();
        let true_base_hz = 1500.0;
        let true_start_sample = 0usize;

        let snr_levels = [-30.0, -31.5];
        let seeds: Vec<u64> = (1..=15).collect();
        let window_half_widths = [2usize, 4, 8, 20, 40, 81, 161];

        println!("SNR(dB) | window_half_width | correct/{}", seeds.len());
        for &snr_db in &snr_levels {
            for &half_width in &window_half_widths {
                let mut correct = 0;
                for &seed in &seeds {
                    let noisy = add_awgn(&clean, snr_db, seed);
                    let evidence = extract_symbol_evidence(
                        &noisy,
                        sample_rate,
                        true_base_hz,
                        true_start_sample,
                    )
                    .expect(
                        "exact-known alignment on a fixture this long must always yield evidence",
                    );
                    let impossible_tone_evidence = extract_impossible_tone_evidence(
                        &noisy,
                        sample_rate,
                        true_base_hz,
                        true_start_sample,
                    )
                    .expect(
                        "exact-known alignment on a fixture this long must always yield evidence",
                    );
                    let (symbol_values, amplitude, noise_stddev) =
                        evidence_to_symbol_values_windowed_clean_reference(
                            &evidence,
                            &impossible_tone_evidence,
                            half_width,
                        );
                    let channel_bit_values = deinterleave_symbol_values(&symbol_values);
                    let channel_amplitude = deinterleave_symbol_values(&amplitude);
                    let channel_noise_stddev = deinterleave_symbol_values(&noise_stddev);
                    let result = sequential_decode_with_confidence_gate(
                        &channel_bit_values,
                        &channel_amplitude,
                        &channel_noise_stddev,
                        2_000_000,
                        crate::wspr_decode::MIN_ACCEPTABLE_METRIC,
                    )
                    .ok()
                    .and_then(unpack_wspr_message);
                    if let Some((callsign, grid, power)) = result {
                        if callsign == "K6BP" && grid == "CM87" && power == 30 {
                            correct += 1;
                        }
                    }
                }
                println!("{snr_db:>7} | {half_width:>18} | {correct}/{}", seeds.len());
            }
        }
    }

    /// Diagnostic: the design doc's OTHER candidate local noise
    /// estimator -- windowed winner/loser variance (`sqrt((winvar+
    /// losevar)/2)` over a local window, same formula the pre-redesign
    /// global scalar used, just localized) -- since the windowed
    /// clean-noise-reference candidate above was just measured to fail
    /// at every window size, and a direct ratio check
    /// (`diagnostic_clean_noise_reference_from_impossible_tones`) ruled
    /// out a scale bug as the explanation (ratio stayed within ~0.97-1.14
    /// of the raw winner/loser value near the failure boundary, not a
    /// 2x-or-more scale mismatch). Also sweeps the summed-variance
    /// correction (`sqrt(winvar+losevar)`, no `/2`) and the amplitude
    /// debias term (`amplitude - k*noise_stddev_raw`) the doc's own
    /// "Windowed winner/loser estimate" section says this candidate
    /// would need -- both already validated in DIRECTION (not magnitude)
    /// by the pre-redesign global `diagnostic_noise_stddev_scale_factor_
    /// sweep_at_the_failure_boundary`/`diagnostic_combined_correction_
    /// sweep_against_full_ladder` diagnostics, but never combined with
    /// real per-symbol windowing until now.
    #[test]
    #[ignore]
    fn diagnostic_windowed_winner_loser_estimator_sweep_at_the_failure_boundary() {
        let sample_rate = 12000u32;
        let clean = wspr_encode_audio("K6BP", "CM87", 30, 1500.0, sample_rate).unwrap();
        let true_base_hz = 1500.0;
        let true_start_sample = 0usize;

        let snr_levels = [-30.0, -31.5];
        let seeds: Vec<u64> = (1..=15).collect();
        let window_half_widths = [8usize, 20, 40];
        // (sum_variance, debias_k) -- sum_variance=false reproduces the
        // OLD /2 formula, just windowed; sum_variance=true is the
        // sqrt(2)-ish correction the scale-factor sweep found helpful.
        let corrections: [(bool, f64); 4] =
            [(false, 0.0), (true, 0.0), (false, 1.13), (true, 1.13)];

        println!(
            "SNR(dB) | half_width | sum_var | debias_k | correct/{}",
            seeds.len()
        );
        for &snr_db in &snr_levels {
            for &half_width in &window_half_widths {
                for &(sum_variance, debias_k) in &corrections {
                    let mut correct = 0;
                    for &seed in &seeds {
                        let noisy = add_awgn(&clean, snr_db, seed);
                        let evidence = extract_symbol_evidence(&noisy, sample_rate, true_base_hz, true_start_sample)
                            .expect("exact-known alignment on a fixture this long must always yield evidence");

                        let mut symbol_values = [0.0f64; WSPR_NUM_SYMBOLS];
                        let mut winners = [0.0f64; WSPR_NUM_SYMBOLS];
                        let mut losers = [0.0f64; WSPR_NUM_SYMBOLS];
                        for i in 0..WSPR_NUM_SYMBOLS {
                            let v0 = evidence[i][0];
                            let v1 = evidence[i][1];
                            symbol_values[i] = v1 - v0;
                            winners[i] = v0.max(v1);
                            losers[i] = v0.min(v1);
                        }

                        let mut amplitude = [0.0f64; WSPR_NUM_SYMBOLS];
                        let mut noise_stddev = [0.0f64; WSPR_NUM_SYMBOLS];
                        for i in 0..WSPR_NUM_SYMBOLS {
                            let lo = i.saturating_sub(half_width);
                            let hi = (i + half_width).min(WSPR_NUM_SYMBOLS - 1);
                            let n = (hi - lo + 1) as f64;
                            let winmean = winners[lo..=hi].iter().sum::<f64>() / n;
                            let losemean = losers[lo..=hi].iter().sum::<f64>() / n;
                            let winvar = winners[lo..=hi]
                                .iter()
                                .map(|x| (x - winmean) * (x - winmean))
                                .sum::<f64>()
                                / n;
                            let losevar = losers[lo..=hi]
                                .iter()
                                .map(|x| (x - losemean) * (x - losemean))
                                .sum::<f64>()
                                / n;
                            let amplitude_raw = (winmean - losemean).max(1e-9);
                            let noise_stddev_raw = if sum_variance {
                                (winvar + losevar).sqrt().max(1e-9)
                            } else {
                                ((winvar + losevar) / 2.0).sqrt().max(1e-9)
                            };
                            amplitude[i] = (amplitude_raw
                                - debias_k * ((winvar + losevar) / 2.0).sqrt())
                            .max(1e-9);
                            noise_stddev[i] = noise_stddev_raw;
                        }

                        let channel_bit_values = deinterleave_symbol_values(&symbol_values);
                        let channel_amplitude = deinterleave_symbol_values(&amplitude);
                        let channel_noise_stddev = deinterleave_symbol_values(&noise_stddev);
                        let result = sequential_decode_with_confidence_gate(
                            &channel_bit_values,
                            &channel_amplitude,
                            &channel_noise_stddev,
                            2_000_000,
                            crate::wspr_decode::MIN_ACCEPTABLE_METRIC,
                        )
                        .ok()
                        .and_then(unpack_wspr_message);
                        if let Some((callsign, grid, power)) = result {
                            if callsign == "K6BP" && grid == "CM87" && power == 30 {
                                correct += 1;
                            }
                        }
                    }
                    println!(
                        "{snr_db:>7} | {half_width:>10} | {sum_variance:>7} | {debias_k:>8} | {correct}/{}",
                        seeds.len()
                    );
                }
            }
        }
    }

    /// Diagnostic, not a correctness assertion: dumps the (amplitude,
    /// noise_stddev) pair `evidence_to_symbol_values()` actually computes
    /// at each rung of the noise ladder, exact known sync (no search
    /// error), to compare against the noise_stddev/amplitude ratios
    /// `wspr_decode.rs`'s own tests have ever validated the sequential
    /// decoder against (0.5 and 0.9 at amplitude=1.0 -- i.e. ratios of
    /// 0.5 and 0.9 -- plus a deliberately-hopeless 5.0). If the ladder's
    /// own failing SNR levels produce a noise_stddev/amplitude ratio well
    /// past 0.9, the decoder's own metric table/max_cycles budget was
    /// simply never validated that deep -- real, unsurprising
    /// under-tuning, not a mystery bug.
    #[test]
    #[ignore]
    fn diagnostic_dump_calibrated_amplitude_and_noise_stddev_per_snr_rung() {
        let sample_rate = 12000u32;
        let clean = wspr_encode_audio("K6BP", "CM87", 30, 1500.0, sample_rate).unwrap();
        let snr_levels = [-20.0, -30.0, -31.5, -32.5, -33.0, -34.0, -34.5, -36.0];
        println!("SNR(dB) | seed | amplitude | noise_stddev | ratio");
        for &snr_db in &snr_levels {
            for seed in 1u64..=3 {
                let noisy = add_awgn(&clean, snr_db, seed);
                let evidence = extract_symbol_evidence(&noisy, sample_rate, 1500.0, 0).unwrap();
                let (_symbol_values, amplitude, noise_stddev) =
                    evidence_to_symbol_values(&evidence);
                // Per-symbol arrays now (Per-Symbol Channel Model
                // Redesign) -- this historical diagnostic printed one
                // global pair, so mean() across the array preserves its
                // original intent (a single comparable summary number)
                // rather than dumping 162 rows.
                let mean = |xs: &[f64; WSPR_NUM_SYMBOLS]| {
                    xs.iter().sum::<f64>() / (WSPR_NUM_SYMBOLS as f64)
                };
                let (mean_amplitude, mean_noise_stddev) = (mean(&amplitude), mean(&noise_stddev));
                println!(
                    "{snr_db:>7} | {seed:>4} | {mean_amplitude:>9.4} | {mean_noise_stddev:>12.4} | {:>5.3}",
                    mean_noise_stddev / mean_amplitude
                );
            }
        }
    }

    /// Diagnostic: quantifies the order-statistics bias in `evidence_to_
    /// symbol_values()`'s `amplitude` estimate. `winner = max(v0,v1)`,
    /// `loser = min(v0,v1)` per symbol -- in *pure noise* (no real signal
    /// separating v0/v1 at all) `max` minus `min` of two random draws is
    /// still strictly positive on average, so `amplitude = mean(winner) -
    /// mean(loser)` is a biased-upward estimate of the true signal
    /// separation, not a clean noise-floor-crossing measurement. Feeds a
    /// silence-only buffer (zero signal, `add_awgn`'s own noise generator
    /// only) straight into `extract_symbol_evidence()`/`evidence_to_
    /// symbol_values()` and reports the resulting amplitude directly --
    /// any amplitude visibly above the `1e-9` floor confirms the bias
    /// exists and roughly how large it is relative to the real signal
    /// amplitudes the noise-ladder dump above measured (millions, at this
    /// fixture's scale).
    #[test]
    #[ignore]
    fn diagnostic_pure_noise_calibration_reveals_amplitude_bias() {
        let sample_rate = 12000u32;
        let clean = wspr_encode_audio("K6BP", "CM87", 30, 1500.0, sample_rate).unwrap();
        // -80dB is, for this fixture's amplitude, indistinguishable from
        // "no real signal at all" -- add_awgn scales noise relative to the
        // real signal's own RMS, so a deep enough negative SNR leaves only
        // the noise process itself in the buffer.
        println!("seed | amplitude (should be ~0 if unbiased) | noise_stddev");
        for seed in 1u64..=5 {
            let silence_plus_noise = add_awgn(&clean, -80.0, seed);
            let evidence =
                extract_symbol_evidence(&silence_plus_noise, sample_rate, 1500.0, 0).unwrap();
            let (_symbol_values, amplitude, noise_stddev) = evidence_to_symbol_values(&evidence);
            let mean =
                |xs: &[f64; WSPR_NUM_SYMBOLS]| xs.iter().sum::<f64>() / (WSPR_NUM_SYMBOLS as f64);
            println!(
                "{seed:>4} | {:>12.4} | {:>12.4}",
                mean(&amplitude),
                mean(&noise_stddev)
            );
        }
    }

    /// Diagnostic: splits the exact-known-sync ladder's "no correct
    /// decode" bucket into its three real, distinct failure modes instead
    /// of lumping them as one "no-decode" count. `GaveUp` means the
    /// sequential decoder exhausted `max_cycles` node expansions without
    /// completing a search at all (a budget/search-efficiency problem);
    /// `LowConfidence` means the search completed but the winning path's
    /// own metric fell below `MIN_ACCEPTABLE_METRIC` (a metric-calibration
    /// problem, and `MIN_ACCEPTABLE_METRIC` was itself only ever validated
    /// at noise_stddev/amplitude ratio ~0.9, not the 0.48-0.71 range this
    /// ladder's own failing rungs sit at); `UnpackFailed` means the
    /// decoder returned a confident bit pattern but `unpack_wspr_message()`
    /// rejected it (checksum/field-range failure -- a "confidently wrong
    /// enough to fail unpacking" case, distinct from both). Which bucket
    /// dominates points at a different candidate cause.
    #[test]
    #[ignore]
    fn diagnostic_exact_known_sync_failure_mode_breakdown() {
        let sample_rate = 12000u32;
        let clean = wspr_encode_audio("K6BP", "CM87", 30, 1500.0, sample_rate).unwrap();
        let snr_levels = [-30.0, -31.5, -32.5, -33.0, -34.0, -34.5, -36.0];
        let seeds = [1u64, 2, 3, 4, 5];

        println!("SNR(dB) | correct | gave_up | low_confidence | unpack_failed");
        for &snr_db in &snr_levels {
            let mut correct = 0;
            let mut gave_up = 0;
            let mut low_confidence = 0;
            let mut unpack_failed = 0;
            for &seed in &seeds {
                let noisy = add_awgn(&clean, snr_db, seed);
                let evidence = extract_symbol_evidence(&noisy, sample_rate, 1500.0, 0).unwrap();
                match decode_from_symbol_evidence(
                    &evidence,
                    2_000_000,
                    crate::wspr_decode::MIN_ACCEPTABLE_METRIC,
                ) {
                    Ok(bits) => match unpack_wspr_message(bits) {
                        Some((callsign, grid, power))
                            if callsign == "K6BP" && grid == "CM87" && power == 30 =>
                        {
                            correct += 1
                        }
                        Some(_) => unpack_failed += 1, // confidently wrong, but not garbage
                        None => unpack_failed += 1,
                    },
                    Err(ConfidenceGateError::GaveUp { .. }) => gave_up += 1,
                    Err(ConfidenceGateError::LowConfidence { .. }) => low_confidence += 1,
                }
            }
            println!("{snr_db:>7} | {correct:>7} | {gave_up:>7} | {low_confidence:>15} | {unpack_failed:>13}");
        }
    }

    /// Diagnostic: sweeps a multiplicative correction factor on
    /// `noise_stddev` before handing it to the decoder, at the SNR rungs
    /// right past the real failure boundary (-30 through -33dB), to see
    /// whether a corrected channel estimate recovers decodes the
    /// uncorrected calibration misses. This is the empirical test of the
    /// order-statistics theory: `symbol_values[i] = v1[i] - v0[i]` is a
    /// difference of two ~independent noisy bins (variance sums, so
    /// stddev scales by sqrt(2) relative to a single bin), but `noise_
    /// stddev = sqrt((winvar+losevar)/2)` *averages* the two per-bin
    /// variances instead of summing them -- structurally under-reporting
    /// the real symbol_values noise by roughly sqrt(2). A factor near
    /// 1.41 winning here would confirm that specific mechanism (not just
    /// "give the decoder a bigger noise_stddev generically helps").
    #[test]
    #[ignore]
    fn diagnostic_noise_stddev_scale_factor_sweep_at_the_failure_boundary() {
        let sample_rate = 12000u32;
        let clean = wspr_encode_audio("K6BP", "CM87", 30, 1500.0, sample_rate).unwrap();
        let snr_levels = [-30.0, -31.5, -32.5, -33.0];
        let seeds = [1u64, 2, 3, 4, 5];
        let noise_stddev_factors = [0.7, 1.0, 1.2, 1.41, 1.6, 2.0];

        println!("SNR(dB) | noise_stddev_factor | correct/5");
        for &snr_db in &snr_levels {
            for &factor in &noise_stddev_factors {
                let mut correct = 0;
                for &seed in &seeds {
                    let noisy = add_awgn(&clean, snr_db, seed);
                    let evidence = extract_symbol_evidence(&noisy, sample_rate, 1500.0, 0).unwrap();
                    let (symbol_values, amplitude, noise_stddev) =
                        evidence_to_symbol_values(&evidence);
                    let channel_bit_values = deinterleave_symbol_values(&symbol_values);
                    let channel_amplitude = deinterleave_symbol_values(&amplitude);
                    let mut scaled_noise_stddev = noise_stddev;
                    for v in scaled_noise_stddev.iter_mut() {
                        *v *= factor;
                    }
                    let channel_noise_stddev = deinterleave_symbol_values(&scaled_noise_stddev);
                    let result = sequential_decode_with_confidence_gate(
                        &channel_bit_values,
                        &channel_amplitude,
                        &channel_noise_stddev,
                        2_000_000,
                        crate::wspr_decode::MIN_ACCEPTABLE_METRIC,
                    )
                    .ok()
                    .and_then(unpack_wspr_message);
                    if let Some((callsign, grid, power)) = result {
                        if callsign == "K6BP" && grid == "CM87" && power == 30 {
                            correct += 1;
                        }
                    }
                }
                println!("{snr_db:>7} | {factor:>19} | {correct}/5");
            }
        }
    }

    /// Diagnostic: tests the combined, mechanistically-derived correction
    /// against the full noise ladder. Two independent corrections, both
    /// motivated by the pure-noise and scale-factor experiments above:
    /// (1) `noise_stddev_corrected = sqrt(winvar + losevar)` -- summing
    /// rather than averaging the two per-bin variances, since `symbol_
    /// values[i] = v1[i] - v0[i]` is a difference of two ~independent
    /// noisy bins (variance sums; the old `sqrt((winvar+losevar)/2)`
    /// under-reports by exactly the sqrt(2) the scale-factor sweep found
    /// helpful). (2) `amplitude_debiased = max(amplitude_raw - k *
    /// noise_stddev_raw, floor)` -- subtracting the order-statistic bias
    /// the pure-noise experiment measured directly (empirically amplitude/
    /// noise_stddev ratio ~1.3-1.4 in pure noise; ~1.13 is the analytic
    /// E[max-min] for two i.i.d. Gaussians in units of their own stddev,
    /// same order of magnitude). Sweeps k over that range to find what the
    /// ladder itself supports, rather than committing to a single
    /// unverified value.
    #[test]
    #[ignore]
    fn diagnostic_combined_correction_sweep_against_full_ladder() {
        let sample_rate = 12000u32;
        let clean = wspr_encode_audio("K6BP", "CM87", 30, 1500.0, sample_rate).unwrap();
        let snr_levels = [-30.0, -31.5, -32.5, -33.0, -33.5, -34.0, -34.5, -36.0];
        let seeds = [1u64, 2, 3, 4, 5];
        let amplitude_debias_ks = [0.0, 1.0, 1.13, 1.3, 1.5];

        println!("SNR(dB) | k | correct/5");
        for &snr_db in &snr_levels {
            for &k in &amplitude_debias_ks {
                let mut correct = 0;
                for &seed in &seeds {
                    let noisy = add_awgn(&clean, snr_db, seed);
                    let evidence = extract_symbol_evidence(&noisy, sample_rate, 1500.0, 0).unwrap();

                    // Re-derive winvar/losevar/amplitude/noise_stddev_raw
                    // directly (evidence_to_symbol_values() itself is not
                    // touched by this diagnostic) to compute the corrected
                    // pair without modifying production code yet.
                    let mut symbol_values = [0.0f64; WSPR_NUM_SYMBOLS];
                    let mut winners = [0.0f64; WSPR_NUM_SYMBOLS];
                    let mut losers = [0.0f64; WSPR_NUM_SYMBOLS];
                    for i in 0..WSPR_NUM_SYMBOLS {
                        let v0 = evidence[i][0];
                        let v1 = evidence[i][1];
                        symbol_values[i] = v1 - v0;
                        winners[i] = v0.max(v1);
                        losers[i] = v0.min(v1);
                    }
                    let mean = |xs: &[f64; WSPR_NUM_SYMBOLS]| {
                        xs.iter().sum::<f64>() / (WSPR_NUM_SYMBOLS as f64)
                    };
                    let variance = |xs: &[f64; WSPR_NUM_SYMBOLS], m: f64| {
                        xs.iter().map(|x| (x - m) * (x - m)).sum::<f64>()
                            / (WSPR_NUM_SYMBOLS as f64)
                    };
                    let winmean = mean(&winners);
                    let losemean = mean(&losers);
                    let winvar = variance(&winners, winmean);
                    let losevar = variance(&losers, losemean);

                    let amplitude_raw = (winmean - losemean).max(1e-9);
                    let noise_stddev_raw = ((winvar + losevar) / 2.0).sqrt().max(1e-9);
                    let noise_stddev_corrected = (winvar + losevar).sqrt().max(1e-9);
                    let amplitude_debiased = (amplitude_raw - k * noise_stddev_raw).max(1e-9);

                    let channel_bit_values = deinterleave_symbol_values(&symbol_values);
                    let result = sequential_decode_with_confidence_gate(
                        &channel_bit_values,
                        &[amplitude_debiased; WSPR_NUM_SYMBOLS],
                        &[noise_stddev_corrected; WSPR_NUM_SYMBOLS],
                        2_000_000,
                        crate::wspr_decode::MIN_ACCEPTABLE_METRIC,
                    )
                    .ok()
                    .and_then(unpack_wspr_message);
                    if let Some((callsign, grid, power)) = result {
                        if callsign == "K6BP" && grid == "CM87" && power == 30 {
                            correct += 1;
                        }
                    }
                }
                println!("{snr_db:>7} | {k:>4} | {correct}/5");
            }
        }
    }

    /// Diagnostic: the impossible-tone-pair noise reference. At each
    /// symbol, tones at index `1 - sync_bit` and `3 - sync_bit` can never
    /// be the real transmitted tone (given the already-known sync bit --
    /// `wspr.rs`'s own `symbols[i] = 2*interleaved[i] + SYNC_VECTOR[i]`
    /// means the transmitted tone is always `sync_bit` or `2+sync_bit`).
    /// Their magnitudes are therefore a clean, always-pure-noise sample at
    /// every symbol -- unlike the winner/loser split, which is contaminated
    /// by the max/min order-statistic bias confirmed in earlier diagnostics.
    /// First dumps how this clean reference compares to the old winner/
    /// loser-derived noise_stddev, then re-runs the full ladder using the
    /// clean reference in place of the old estimate (amplitude left as the
    /// raw winner/loser separation, uncorrected) to see whether a cleaner
    /// noise estimate alone -- no debiasing hack -- closes more of the gap
    /// than the previous commit's empirical k-correction did.
    #[test]
    #[ignore]
    fn diagnostic_clean_noise_reference_from_impossible_tones() {
        let sample_rate = 12000u32;
        let clean = wspr_encode_audio("K6BP", "CM87", 30, 1500.0, sample_rate).unwrap();
        let snr_levels = [
            -20.0, -30.0, -31.5, -32.5, -33.0, -33.5, -34.0, -34.5, -36.0,
        ];
        let seeds = [1u64, 2, 3, 4, 5];

        println!("=== comparison at 3 seeds per rung ===");
        println!("SNR(dB) | seed | noise_stddev_raw | noise_stddev_clean | ratio_clean/raw");
        for &snr_db in &snr_levels {
            for seed in 1u64..=3 {
                let noisy = add_awgn(&clean, snr_db, seed);
                let tone_mags =
                    extract_all_four_tone_magnitudes(&noisy, sample_rate, 1500.0, 0).unwrap();

                let mut winners = [0.0f64; WSPR_NUM_SYMBOLS];
                let mut losers = [0.0f64; WSPR_NUM_SYMBOLS];
                let mut clean_noise_samples = Vec::with_capacity(WSPR_NUM_SYMBOLS * 2);
                for i in 0..WSPR_NUM_SYMBOLS {
                    let sync_bit = SYNC_VECTOR[i] as usize;
                    let v0 = tone_mags[i][sync_bit];
                    let v1 = tone_mags[i][2 + sync_bit];
                    winners[i] = v0.max(v1);
                    losers[i] = v0.min(v1);
                    clean_noise_samples.push(tone_mags[i][1 - sync_bit]);
                    clean_noise_samples.push(tone_mags[i][3 - sync_bit]);
                }
                let mean = |xs: &[f64; WSPR_NUM_SYMBOLS]| {
                    xs.iter().sum::<f64>() / (WSPR_NUM_SYMBOLS as f64)
                };
                let variance = |xs: &[f64; WSPR_NUM_SYMBOLS], m: f64| {
                    xs.iter().map(|x| (x - m) * (x - m)).sum::<f64>() / (WSPR_NUM_SYMBOLS as f64)
                };
                let winmean = mean(&winners);
                let losemean = mean(&losers);
                let winvar = variance(&winners, winmean);
                let losevar = variance(&losers, losemean);
                let noise_stddev_raw = ((winvar + losevar) / 2.0).sqrt().max(1e-9);

                let n = clean_noise_samples.len() as f64;
                let clean_mean = clean_noise_samples.iter().sum::<f64>() / n;
                let clean_var = clean_noise_samples
                    .iter()
                    .map(|x| (x - clean_mean) * (x - clean_mean))
                    .sum::<f64>()
                    / n;
                let noise_stddev_clean = clean_var.sqrt().max(1e-9);

                println!(
                    "{snr_db:>7} | {seed:>4} | {noise_stddev_raw:>16.4} | {noise_stddev_clean:>19.4} | {:>6.3}",
                    noise_stddev_clean / noise_stddev_raw
                );
            }
        }

        println!("\n=== full ladder using clean noise reference, raw amplitude ===");
        println!("SNR(dB) | correct/5");
        for &snr_db in &snr_levels {
            let mut correct = 0;
            for &seed in &seeds {
                let noisy = add_awgn(&clean, snr_db, seed);
                let tone_mags =
                    extract_all_four_tone_magnitudes(&noisy, sample_rate, 1500.0, 0).unwrap();

                let mut symbol_values = [0.0f64; WSPR_NUM_SYMBOLS];
                let mut winners = [0.0f64; WSPR_NUM_SYMBOLS];
                let mut losers = [0.0f64; WSPR_NUM_SYMBOLS];
                let mut clean_noise_samples = Vec::with_capacity(WSPR_NUM_SYMBOLS * 2);
                for i in 0..WSPR_NUM_SYMBOLS {
                    let sync_bit = SYNC_VECTOR[i] as usize;
                    let v0 = tone_mags[i][sync_bit];
                    let v1 = tone_mags[i][2 + sync_bit];
                    symbol_values[i] = v1 - v0;
                    winners[i] = v0.max(v1);
                    losers[i] = v0.min(v1);
                    clean_noise_samples.push(tone_mags[i][1 - sync_bit]);
                    clean_noise_samples.push(tone_mags[i][3 - sync_bit]);
                }
                let mean = |xs: &[f64; WSPR_NUM_SYMBOLS]| {
                    xs.iter().sum::<f64>() / (WSPR_NUM_SYMBOLS as f64)
                };
                let winmean = mean(&winners);
                let losemean = mean(&losers);
                let amplitude_raw = (winmean - losemean).max(1e-9);

                let n = clean_noise_samples.len() as f64;
                let clean_mean = clean_noise_samples.iter().sum::<f64>() / n;
                let clean_var = clean_noise_samples
                    .iter()
                    .map(|x| (x - clean_mean) * (x - clean_mean))
                    .sum::<f64>()
                    / n;
                let noise_stddev_clean = clean_var.sqrt().max(1e-9);

                let channel_bit_values = deinterleave_symbol_values(&symbol_values);
                let result = sequential_decode_with_confidence_gate(
                    &channel_bit_values,
                    &[amplitude_raw; WSPR_NUM_SYMBOLS],
                    &[noise_stddev_clean; WSPR_NUM_SYMBOLS],
                    2_000_000,
                    crate::wspr_decode::MIN_ACCEPTABLE_METRIC,
                )
                .ok()
                .and_then(unpack_wspr_message);
                if let Some((callsign, grid, power)) = result {
                    if callsign == "K6BP" && grid == "CM87" && power == 30 {
                        correct += 1;
                    }
                }
            }
            println!("{snr_db:>7} | {correct}/5");
        }
    }

    /// Diagnostic: `hams_open` commit `1e65753b` (`wspr_decode.rs`) proved
    /// `sequential_decode`/`fano_bit_metric` decode correctly 10/10 at the
    /// real failing ratio range (0.48-0.71) when given a PERFECTLY known
    /// channel model -- ruling out a decoder-algorithm bug and narrowing
    /// the real cause to this function's own calibration: the real,
    /// FFT-extracted `symbol_values[i] = v1[i]-v0[i]` distribution at a
    /// failing SNR must deviate from the bipolar+Gaussian(amplitude,
    /// noise_stddev) model in some way the single global ratio doesn't
    /// capture, since the reported ratio alone looks perfectly benign.
    ///
    /// This test checks the most likely candidate directly: FFT bin
    /// magnitudes under AWGN are Rice-distributed (signal+noise) or
    /// Rayleigh-distributed (noise-only), not Gaussian -- a difference of
    /// two such magnitudes is not itself Gaussian, especially once SNR is
    /// low enough that the "winner" bin is sometimes noise-dominated. If
    /// that's the real mechanism, the empirical per-symbol z-scores
    /// (using each symbol's OWN known-correct-bit sign, so this measures
    /// distribution shape, not decode correctness) should show real skew
    /// and/or heavier-than-Gaussian tails (more extreme outliers than a
    /// true Gaussian would produce), which is exactly the kind of thing
    /// that could tank a handful of symbols' own branch metrics hard
    /// enough to sink `sequential_decode`'s cumulative-sum path metric
    /// even when most symbols are individually fine -- consistent with
    /// the 100%-`LowConfidence`/0%-`GaveUp` split already measured
    /// (`diagnostic_exact_known_sync_failure_mode_breakdown`).
    #[test]
    #[ignore]
    fn diagnostic_symbol_value_distribution_shape_at_a_failing_snr_rung() {
        let sample_rate = 12000u32;
        let clean = wspr_encode_audio("K6BP", "CM87", 30, 1500.0, sample_rate).unwrap();
        let symbols = wspr_encode_symbols("K6BP", "CM87", 30).unwrap();
        // Ground truth per-symbol data bit, in the SAME real-transmission
        // order extract_symbol_evidence()'s [v0,v1] pairs use -- per
        // wspr.rs's own symbols[i] = 2*interleaved[i] + SYNC_VECTOR[i].
        let true_data_bit: Vec<u8> = symbols.iter().map(|&s| (s >> 1) & 1).collect();

        let snr_db = -32.5; // squarely in the failing range per the exact-known-sync ladder.
        let seeds = [1u64, 2, 3, 4, 5, 6, 7, 8, 9, 10];

        let mut zscores: Vec<f64> = Vec::with_capacity(WSPR_NUM_SYMBOLS * seeds.len());
        for &seed in &seeds {
            let noisy = add_awgn(&clean, snr_db, seed);
            let evidence = extract_symbol_evidence(&noisy, sample_rate, 1500.0, 0).unwrap();
            let (symbol_values, amplitude, noise_stddev) = evidence_to_symbol_values(&evidence);
            for i in 0..WSPR_NUM_SYMBOLS {
                // Expected sign per the true bit: data_bit=1 -> +amplitude, data_bit=0 -> -amplitude.
                // amplitude[i]/noise_stddev[i] are now LOCAL per-symbol
                // estimates (Per-Symbol Channel Model Redesign), which is
                // actually the more correct thing to z-score against here.
                let expected_mean = if true_data_bit[i] == 1 {
                    amplitude[i]
                } else {
                    -amplitude[i]
                };
                zscores.push((symbol_values[i] - expected_mean) / noise_stddev[i]);
            }
        }

        let n = zscores.len() as f64;
        let mean = zscores.iter().sum::<f64>() / n;
        let variance = zscores.iter().map(|z| (z - mean) * (z - mean)).sum::<f64>() / n;
        let stddev = variance.sqrt();
        let skewness = zscores
            .iter()
            .map(|z| ((z - mean) / stddev).powi(3))
            .sum::<f64>()
            / n;
        let excess_kurtosis = zscores
            .iter()
            .map(|z| ((z - mean) / stddev).powi(4))
            .sum::<f64>()
            / n
            - 3.0;
        let max_abs_z = zscores.iter().fold(0.0f64, |m, &z| m.max(z.abs()));
        let extreme_count = zscores.iter().filter(|&&z| z.abs() > 3.0).count();
        // For N truly-iid-Gaussian samples, P(|Z|>3) ~= 0.0027 per sample.
        let expected_extreme_count = 0.0027 * n;

        println!("=== symbol_value z-score distribution shape at {snr_db}dB, n={n} ===");
        println!("mean={mean:.4} (Gaussian model implies ~0), stddev={stddev:.4} (implies ~1)");
        println!("skewness={skewness:.4} (Gaussian implies ~0)");
        println!("excess_kurtosis={excess_kurtosis:.4} (Gaussian implies ~0; heavier tails than Gaussian is positive)");
        println!("max |z|={max_abs_z:.4}");
        println!("|z|>3 count: {extreme_count} observed vs {expected_extreme_count:.2} expected under a true Gaussian");
        // Exploratory diagnostic -- prints the real shape rather than
        // asserting a specific verdict, matching this codebase's own
        // established convention for this whole investigation. A reader
        // decides from the printed numbers whether the tail/skew is
        // large enough to explain the gap; no single threshold here is
        // principled enough to hard-assert against.
        //
        // REAL RESULT, measured 2026-09-01: at -32.5dB, skewness=-0.055
        // and excess_kurtosis=-0.053 -- both essentially zero, i.e. the
        // Gaussian SHAPE assumption is fine, not the culprit. But
        // stddev=1.72 (should be ~1.0 if noise_stddev were correctly
        // calibrated against ground truth) -- a real, substantial
        // variance underestimate, on top of everything the earlier
        // calibration experiments already found. CAVEAT on that number:
        // it's pooled across 10 seeds using each seed's OWN amplitude/
        // noise_stddev estimate, and those per-run estimates themselves
        // vary seed-to-seed (amplitude is a biased order statistic, per
        // diagnostic_pure_noise_calibration_reveals_amplitude_bias) --
        // so 1.72 is an upper bound on true per-symbol miscalibration,
        // conflating it with real run-to-run estimation variance, not a
        // clean isolated measurement of per-symbol noise alone. Doesn't
        // change the conclusion below (the scale-factor sweep failure is
        // independent of this pooling, and skew/kurtosis ~0 is robust to
        // it) -- but don't treat "1.72" as more precise than it is; a
        // per-seed breakdown would separate the two components if anyone
        // needs the exact split, not yet run. Re-running
        // `diagnostic_noise_stddev_scale_factor_sweep_at_the_failure_
        // boundary` confirmed even this specific, ground-truth-measured
        // factor (already inside the 0.7-2.0 range that sweep tests)
        // gives 0/5 at -31.5dB and below -- so correcting the SCALAR
        // magnitude of noise_stddev still isn't sufficient, even using
        // the empirically correct value. This narrows the real
        // conclusion further, not just repeats it: the single-global-
        // scalar channel model (one amplitude, one noise_stddev shared
        // across all 162 symbols) is itself too crude to describe real,
        // per-symbol-varying reliability at low SNR -- some symbols'
        // real per-symbol noise is much worse than others' (consistent
        // with FFT-magnitude estimation being inherently per-symbol-
        // variable, not a fixed global quantity), and no single scalar
        // correction to a global noise_stddev can fix that. This is
        // consistent with, and sharpens, this file's earlier "decoder
        // algorithm capability gap" conclusion (see the top-level
        // doc-comment history) -- but the gap is
        // now precisely located: a per-symbol (not global-scalar)
        // reliability/confidence model is what `wsprd`'s real decoder
        // has and this one doesn't, not a vaguer "the search algorithm
        // itself is worse." A real fix would estimate per-symbol
        // amplitude/noise_stddev (or an equivalent local confidence
        // weight) rather than one number for the whole transmission --
        // a genuine, scoped redesign of `evidence_to_symbol_values()`'s
        // output shape and `fano_bit_metric()`'s inputs, not another
        // scalar-constant sweep.
    }

    /// Regression test for the bug documented on `find_sync()`'s own doc
    /// comment: a `freq_hi_hz` above the Nyquist frequency for
    /// `sample_rate` used to reach `spectrum_matrix()`'s own
    /// `buf[bin].norm()` with a bin index past the FFT's valid range and
    /// panic with a plain "index out of bounds," instead of returning
    /// `None` the way an equally-invalid too-short `samples` buffer
    /// already does. Confirmed to panic before the fix with exactly
    /// this input (`sample_rate=12000`, `freq_hi_hz=20_000.0`, Nyquist
    /// = 6000Hz) against a `samples` buffer large enough that the
    /// length precondition alone wouldn't already return `None` first
    /// (masking the real bug under test).
    #[test]
    fn find_sync_returns_none_instead_of_panicking_on_a_freq_hi_hz_above_nyquist() {
        let sample_rate = 12000u32;
        let samples = vec![0i16; 3 * required_window_samples(sample_rate)];
        let result = find_sync(&samples, sample_rate, 0.0, 20_000.0, 100, 0.0);
        assert_eq!(
            result, None,
            "a freq_hi_hz above sample_rate/2 must be rejected as None, not searched"
        );
    }

    /// Same class of failure, the other trigger named in `find_sync()`'s own
    /// doc comment: `freq_hi_hz = f64::INFINITY` used to overflow the
    /// `bin_hi = ... as usize + 3` addition and panic with "attempt to
    /// add with overflow" (Rust's float-to-int cast saturates infinity
    /// to `usize::MAX`, so the `+ 3` right after it is what actually
    /// overflowed) before ever reaching `spectrum_matrix()`. A NaN
    /// `freq_lo_hz`/`freq_hi_hz` pair is checked too, since the
    /// pre-fix guard (`freq_lo_hz < 0.0 || freq_hi_hz <= freq_lo_hz`)
    /// used direct float comparisons that are all silently `false` for
    /// NaN, letting it slip past unnoticed -- confirmed this specific
    /// NaN case happened not to panic even pre-fix (it degenerated into
    /// a harmless, meaningless near-zero-Hz search instead), but it's
    /// still real, silently-wrong-input-accepted behavior `is_finite()`
    /// now closes explicitly rather than by accident.
    #[test]
    fn find_sync_returns_none_instead_of_panicking_on_a_non_finite_freq_hi_hz() {
        let sample_rate = 12000u32;
        let samples = vec![0i16; 3 * required_window_samples(sample_rate)];
        assert_eq!(
            find_sync(&samples, sample_rate, 0.0, f64::INFINITY, 100, 0.0),
            None
        );
        assert_eq!(
            find_sync(&samples, sample_rate, f64::NAN, f64::NAN, 100, 0.0),
            None
        );
    }

    /// Regression test for the bug documented on `extract_all_four_tone_
    /// magnitudes()`'s own doc comment: an out-of-range or non-finite
    /// `base_hz` reached raw bin-index arithmetic and panicked, two
    /// different ways, instead of returning the same `None` a too-short
    /// `samples` buffer already gets. Exercises both call paths
    /// (`extract_symbol_evidence()` and `extract_impossible_tone_
    /// evidence()`), since both are thin wrappers around the one shared,
    /// now-fixed function, and both real panics found while writing this
    /// claim: `base_hz = f64::INFINITY` (overflow on `base_bin + 3`) and
    /// `base_hz = 11999.0` at `sample_rate = 12000` (a finite, plausible-
    /// looking value -- e.g. a caller confusing a dial/RF frequency with
    /// an audio baseband one -- that's still effectively out of range,
    /// causing a plain FFT-bin-index-out-of-bounds panic instead).
    #[test]
    fn extract_all_four_tone_magnitudes_returns_none_instead_of_panicking_on_a_non_finite_or_out_of_range_base_hz(
    ) {
        let sample_rate = 12000u32;
        // Large enough that the length precondition alone doesn't
        // already return None first, masking the real bug under test.
        let samples = vec![0i16; 3 * required_window_samples(sample_rate)];

        for base_hz in [f64::INFINITY, f64::NAN, f64::NEG_INFINITY, 11999.0, -1.0] {
            assert_eq!(
                extract_symbol_evidence(&samples, sample_rate, base_hz, 0),
                None,
                "extract_symbol_evidence must reject base_hz={base_hz} as None, not panic"
            );
            assert_eq!(
                extract_impossible_tone_evidence(&samples, sample_rate, base_hz, 0),
                None,
                "extract_impossible_tone_evidence must reject base_hz={base_hz} as None, not panic"
            );
        }
    }

    /// Happy path for `extract_impossible_tone_evidence()`: on a clean,
    /// noise-free transmission at a known alignment, the two "impossible"
    /// tone bins per symbol must be near-silent compared with the real
    /// winner tone `extract_symbol_evidence()` reports for the same
    /// symbol. Also proves `evidence_to_symbol_values_windowed_clean_
    /// reference()` runs on real extracted data and returns per-symbol
    /// arrays whose `noise_stddev` is tiny on a clean signal while its
    /// `amplitude` stays large.
    #[test]
    // Tests [@ANCHOR: extract_impossible_tone_evidence]
    // Tests [@ANCHOR: evidence_to_symbol_values_windowed_clean_reference]
    fn impossible_tone_evidence_is_near_silent_on_a_clean_signal() {
        let symbols = wspr_encode_symbols("K6BP", "CM87", 30).unwrap();
        let sample_rate = 12000u32;
        let base_bin = (1500.0 / WSPR_SYMBOL_RATE_HZ).round() as usize;
        let base_hz = (base_bin as f64) * WSPR_SYMBOL_RATE_HZ;
        let audio = wspr_modulate(&symbols, base_hz, sample_rate).unwrap();

        let evidence = extract_symbol_evidence(&audio, sample_rate, base_hz, 0).unwrap();
        let impossible = extract_impossible_tone_evidence(&audio, sample_rate, base_hz, 0)
            .expect("clean fixture must be long enough for a full window");
        for i in 0..WSPR_NUM_SYMBOLS {
            let winner = evidence[i][0].max(evidence[i][1]);
            assert!(winner > 0.0, "symbol {i}: real tone must have energy");
            for (k, &m) in impossible[i].iter().enumerate() {
                assert!(
                    m.is_finite() && m < 0.2 * winner,
                    "symbol {i} impossible bin {k}: {m} must be far below the real tone {winner}"
                );
            }
        }

        let (values, amplitude, noise_stddev) =
            evidence_to_symbol_values_windowed_clean_reference(&evidence, &impossible, 20);
        for i in 0..WSPR_NUM_SYMBOLS {
            assert!(values[i].is_finite());
            assert!(
                noise_stddev[i] < 0.2 * amplitude[i],
                "symbol {i}: clean signal must give noise_stddev {} well below amplitude {}",
                noise_stddev[i],
                amplitude[i]
            );
        }
    }

    /// Confirms the fix didn't tighten the valid range: a `base_hz`
    /// exactly at (or safely under) the Nyquist frequency, and a
    /// `freq_hi_hz` exactly at Nyquist, must still work exactly as
    /// before -- the guard is a lower/upper bound
    /// check, not a change to the values that were already valid.
    #[test]
    fn nyquist_boundary_frequencies_still_work_normally() {
        let sample_rate = 12000u32;
        let symbols = wspr_encode_symbols("K6BP", "CM87", 30).unwrap();
        let base_hz = 1500.0;
        let audio = wspr_modulate(&symbols, base_hz, sample_rate).unwrap();
        assert!(
            extract_symbol_evidence(&audio, sample_rate, base_hz, 0).is_some(),
            "an ordinary, well-in-range base_hz must still work after the fix"
        );

        let samples = vec![0i16; 3 * required_window_samples(sample_rate)];
        // freq_hi_hz exactly at Nyquist -- must not be rejected (only
        // strictly ABOVE Nyquist is invalid).
        assert!(
            find_sync(
                &samples,
                sample_rate,
                100.0,
                sample_rate as f64 / 2.0,
                100,
                0.0
            )
            .is_some(),
            "freq_hi_hz exactly at Nyquist must still be accepted"
        );
    }

    /// A degenerate `sample_rate == 0` (e.g. an unconfigured/uninitialized
    /// audio device reporting a zero rate before real capture starts) must
    /// return `None`, not reach `samples_per_symbol(0) == 0` and plan a
    /// zero-length FFT -- an untested block size this module's own
    /// documented "STFT block length equals samples_per_symbol()" design
    /// was never meant to be exercised at. Checked directly on
    /// `extract_all_four_tone_magnitudes()`'s two public callers, since
    /// `find_sync()`'s own `sample_rate == 0` case is separately covered
    /// by its own Nyquist-derived rejection (`nyquist_hz` becomes `0.0`,
    /// and `freq_hi_hz` must be `> freq_lo_hz >= 0.0`) as well as its own
    /// explicit guard.
    #[test]
    fn sample_rate_zero_returns_none_instead_of_reaching_a_zero_length_fft() {
        let samples = vec![0i16; 1000];
        assert_eq!(extract_symbol_evidence(&samples, 0, 0.0, 0), None);
        assert_eq!(extract_impossible_tone_evidence(&samples, 0, 0.0, 0), None);
        assert_eq!(find_sync(&samples, 0, 0.0, 100.0, 10, 0.0), None);
    }

    // Tests [@ANCHOR: samples_per_symbol]
    #[test]
    fn samples_per_symbol_is_the_rounded_symbol_period_in_samples() {
        // 12000 / (12000/8192) is exactly 8192; the rate scales it linearly.
        assert_eq!(samples_per_symbol(12000), 8192);
        assert_eq!(samples_per_symbol(48000), 32768);
        assert_eq!(samples_per_symbol(6000), 4096);
        // 8000 / 1.46484375 = 5461.33..., which rounds down to 5461.
        assert_eq!(samples_per_symbol(8000), 5461);
        assert_eq!(samples_per_symbol(0), 0);
    }

    // Tests [@ANCHOR: required_window_samples]
    #[test]
    fn required_window_samples_is_162_symbols_of_audio() {
        assert_eq!(required_window_samples(12000), 162 * 8192);
        assert_eq!(required_window_samples(12000), 1_327_104);
        assert_eq!(required_window_samples(8000), 162 * 5461);
        assert_eq!(required_window_samples(0), 0);
    }

    // Tests [@ANCHOR: decimate_4x_box_average]
    #[test]
    fn decimate_4x_box_average_averages_groups_of_four_and_drops_the_remainder() {
        assert_eq!(
            decimate_4x_box_average(&[1, 2, 3, 4, 5, 6, 7, 8]),
            vec![2, 6]
        );
        // A trailing partial group of 1-3 samples is dropped, not padded.
        assert_eq!(
            decimate_4x_box_average(&[1, 2, 3, 4, 100, 100, 100]),
            vec![2]
        );
        assert!(decimate_4x_box_average(&[9, 9, 9]).is_empty());
        assert!(decimate_4x_box_average(&[]).is_empty());
        // Integer division truncates toward zero: 10/4 = 2, -10/4 = -2.
        assert_eq!(decimate_4x_box_average(&[1, 2, 3, 4]), vec![2]);
        assert_eq!(decimate_4x_box_average(&[-1, -2, -3, -4]), vec![-2]);
        // The sum is taken in i32, so full-scale input neither overflows nor wraps.
        assert_eq!(decimate_4x_box_average(&[i16::MAX; 4]), vec![i16::MAX]);
        assert_eq!(decimate_4x_box_average(&[i16::MIN; 4]), vec![i16::MIN]);
    }

    // Tests [@ANCHOR: evidence_to_symbol_values]
    #[test]
    fn evidence_to_symbol_values_uses_the_documented_window_and_summed_variance() {
        // Evidence (v0, v1) = (0, 1) on even symbols and (0, 2) on odd ones: the loser is always
        // 0, the winner (v1) alternates 1, 2. Expected values below are worked by hand from the
        // documented formulas with the production half-width of 20.
        let mut evidence = [[0.0f64; 2]; WSPR_NUM_SYMBOLS];
        for (i, e) in evidence.iter_mut().enumerate() {
            e[1] = 1.0 + (i % 2) as f64;
        }
        let (values, amplitude, noise) = evidence_to_symbol_values(&evidence);
        for (i, v) in values.iter().enumerate() {
            assert_eq!(*v, 1.0 + (i % 2) as f64, "symbol value is v1 - v0 at {i}");
        }
        // Symbol 0: window is symbols 0..=20 (clamped at the start): 11 even, 10 odd.
        assert!((amplitude[0] - 31.0 / 21.0).abs() < 1e-12);
        assert!((noise[0] - (110.0f64 / 441.0).sqrt()).abs() < 1e-12);
        // Symbol 81: window 61..=101, 20 even and 21 odd.
        assert!((amplitude[81] - 62.0 / 41.0).abs() < 1e-12);
        assert!((noise[81] - (420.0f64 / 1681.0).sqrt()).abs() < 1e-12);
        // The window is the same one the explicit-half-width entry point uses.
        let direct =
            evidence_to_symbol_values_windowed(&evidence, CHANNEL_ESTIMATE_WINDOW_HALF_WIDTH);
        assert_eq!((values, amplitude, noise), direct);
    }

    // Tests [@ANCHOR: evidence_to_symbol_values]
    #[test]
    fn evidence_to_symbol_values_floors_a_silent_or_flat_input() {
        // All-zero evidence (silence) must not give the decoder a zero amplitude or stddev.
        let (values, amplitude, noise) = evidence_to_symbol_values(&[[0.0; 2]; WSPR_NUM_SYMBOLS]);
        assert!(values.iter().all(|&v| v == 0.0));
        assert!(amplitude.iter().all(|&a| a == 1e-9));
        assert!(noise.iter().all(|&n| n == 1e-9));
        // A constant (1, 3) pair: separation 2, zero variance so the stddev floor applies.
        let (values, amplitude, noise) = evidence_to_symbol_values(&[[1.0, 3.0]; WSPR_NUM_SYMBOLS]);
        assert!(values.iter().all(|&v| v == 2.0));
        assert!(amplitude.iter().all(|&a| (a - 2.0).abs() < 1e-12));
        assert!(noise.iter().all(|&n| n == 1e-9));
    }

    // Tests [@ANCHOR: decode_band]
    // Tests [@ANCHOR: wspr_sync_band_message_struct]
    /// Simulated band: four stations at different frequencies, start
    /// offsets and levels, plus white noise, in one 12 kHz capture. Every
    /// one must come out of `decode_band()`.
    #[test]
    fn decode_band_finds_every_station_in_a_simulated_band() {
        let sample_rate = 12000u32;
        let spsym = samples_per_symbol(sample_rate);
        let stations = [
            ("K1ABC", "FN42", 37, 1420.0, 0usize, 0.18),
            ("W6XYZ", "CM87", 30, 1462.0, spsym, 0.10),
            ("DL1ABC", "JO62", 23, 1503.0, 2 * spsym, 0.14),
            ("VK2ABC", "QF56", 10, 1561.0, 3 * spsym, 0.12),
        ];
        let total = required_window_samples(sample_rate) + 5 * spsym;
        let mut mix = vec![0i32; total];
        for (call, grid, power, hz, offset, amp) in stations {
            let audio = wspr_encode_audio(call, grid, power, hz, sample_rate).unwrap();
            for (i, s) in audio.iter().enumerate() {
                mix[offset + i] += (*s as f64 * amp) as i32;
            }
        }
        let band: Vec<i16> = mix.iter().map(|&v| v.clamp(-32768, 32767) as i16).collect();
        let noisy = add_awgn(&band, -3.0, 11);
        let heard = decode_band(
            &noisy,
            sample_rate,
            1400.0,
            1600.0,
            4 * spsym,
            MIN_SYNC_SCORE,
            2_000_000,
            crate::wspr_decode::MIN_ACCEPTABLE_METRIC,
        );
        let calls: Vec<&str> = heard.iter().map(|m| m.callsign.as_str()).collect();
        assert_eq!(calls, ["K1ABC", "W6XYZ", "DL1ABC", "VK2ABC"], "{heard:?}");
        assert_eq!(heard[1].grid, "CM87");
        assert_eq!(heard[2].power_dbm, 23);
        assert!((heard[3].base_hz - 1561.0).abs() < 2.0);
    }

    // Tests [@ANCHOR: estimate_snr_db]
    #[test]
    fn estimate_snr_db_tracks_the_noise_added() {
        let sample_rate = 12000u32;
        let audio = wspr_encode_audio("K1ABC", "FN42", 37, 1500.0, sample_rate).unwrap();
        let symbols = wspr_encode_symbols("K1ABC", "FN42", 37).unwrap();
        // White noise over the 6 kHz Nyquist band: the 2500 Hz figure is 10*log10(6000/2500) = 3.8 dB above it.
        for (total_db, seed) in [(-10.0, 1u64), (-20.0, 2), (-26.0, 3)] {
            let noisy = add_awgn(&audio, total_db, seed);
            let got = estimate_snr_db(&noisy, sample_rate, 1500.0, 0, &symbols).unwrap();
            let want = total_db + 3.8;
            assert!(
                (got as f64 - want).abs() <= 2.5,
                "{total_db}: got {got}, want about {want}"
            );
        }
        assert_eq!(
            estimate_snr_db(&audio[..1000], sample_rate, 1500.0, 0, &symbols),
            None
        );
        assert_eq!(
            estimate_snr_db(&audio, sample_rate, 1500.0, 0, &symbols[..10]),
            None
        );
    }

    // Tests [@ANCHOR: band_message_snr_db]
    #[test]
    fn band_message_snr_db_finds_the_start_and_measures_the_message() {
        let sample_rate = 12000u32;
        let audio = wspr_encode_audio("K1ABC", "FN42", 37, 1500.0, sample_rate).unwrap();
        let noisy = add_awgn(&audio, -20.0, 2);
        let got = band_message_snr_db(&noisy, sample_rate, 1500.0, 0, "K1ABC", "FN42", 37).unwrap();
        // -20 dB over 6 kHz is -16.2 dB in 2500 Hz.
        assert!((got as f64 + 16.2).abs() <= 2.5, "{got}");
        assert_eq!(
            band_message_snr_db(&noisy[..1000], sample_rate, 1500.0, 0, "K1ABC", "FN42", 37),
            None
        );
    }

    // Tests [@ANCHOR: spots_json]
    #[test]
    fn spots_json_is_what_ingest_spots_takes() {
        let msg = |call: &str, snr| BandMessage {
            callsign: call.into(),
            grid: "FN42".into(),
            power_dbm: 37,
            base_hz: 1499.6,
            snr_db: snr,
        };
        let json = spots_json(
            &[msg("K1ABC", Some(-12)), msg("W1AW", None)],
            14_095_600,
            "2026-12-22T16:02:00Z",
        );
        assert_eq!(
            json,
            r#"[{"tx_call":"K1ABC","tx_grid":"FN42","snr_db":-12,"power_dbm":37,"freq_hz":14097100,"heard_at":"2026-12-22T16:02:00Z"}]"#
        );
        assert_eq!(spots_json(&[], 14_095_600, "x"), "[]");
    }

    // Tests [@ANCHOR: decode_band]
    #[test]
    fn decode_band_reports_each_stations_snr() {
        let sample_rate = 12000u32;
        let spsym = samples_per_symbol(sample_rate);
        let audio = wspr_encode_audio("K1ABC", "FN42", 37, 1480.0, sample_rate).unwrap();
        let mut padded = vec![0i16; spsym];
        padded.extend_from_slice(&audio);
        padded.extend_from_slice(&[0i16; 4]);
        let noisy = add_awgn(&padded, -20.0, 5);
        let heard = decode_band(
            &noisy,
            sample_rate,
            1400.0,
            1600.0,
            4 * spsym,
            MIN_SYNC_SCORE,
            2_000_000,
            crate::wspr_decode::MIN_ACCEPTABLE_METRIC,
        );
        assert_eq!(heard.len(), 1, "{heard:?}");
        let snr = heard[0].snr_db.expect("measurable");
        assert!((snr as f64 - (-20.0 + 3.8)).abs() <= 3.0, "{snr}");
    }
}
