// SPDX-License-Identifier: AGPL-3.0-or-later
//! Q65 decoder: soft symbol likelihoods from tone powers, belief propagation on the code's graph over GF(64), and the CRC check
//! (docs/references/Q65_SPEC.md section 8). Own implementation written from the code's definition in section 4.
use super::rx::{find_candidates, symbol_powers};
use super::{crc12, encode, CHECK_INPUT, CHECK_WEIGHT_LOG, CODEWORD_SYMBOLS, EXP, MESSAGE_SYMBOLS};

// [@ANCHOR: ham_digital_modes_q65_dist]
/// Probabilities of the 64 values of one six-bit symbol.
pub type Dist = [f64; 64];

const FLOOR: f64 = 1e-15;

// [@ANCHOR: ham_digital_modes:q65_log_table]
const fn log_table() -> [u8; 64] {
    let mut l = [0u8; 64];
    let mut i = 0;
    while i < 63 {
        l[EXP[i] as usize] = i as u8;
        i += 1;
    }
    l
}
const LOG: [u8; 64] = log_table();

// [@ANCHOR: ham_digital_modes:q65_gf_mul]
fn gf_mul(a: u8, b: u8) -> u8 {
    if a == 0 || b == 0 {
        0
    } else {
        EXP[(usize::from(LOG[a as usize]) + usize::from(LOG[b as usize])) % 63]
    }
}

// [@ANCHOR: ham_digital_modes:q65_wht]
fn wht(a: &mut Dist) {
    let mut h = 1;
    while h < 64 {
        for i in (0..64).step_by(2 * h) {
            for j in i..i + h {
                let (x, y) = (a[j], a[j + h]);
                a[j] = x + y;
                a[j + h] = x - y;
            }
        }
        h *= 2;
    }
}

/// Distribution of the xor of two independent symbols (their probabilities convolved over xor, by Walsh-Hadamard transforms).
// [@ANCHOR: ham_digital_modes:q65_xor_conv]
fn xor_conv(a: &Dist, b: &Dist) -> Dist {
    let (mut fa, mut fb) = (*a, *b);
    wht(&mut fa);
    wht(&mut fb);
    for i in 0..64 {
        fa[i] *= fb[i];
    }
    wht(&mut fa);
    normalise(&mut fa.map(|v| v / 64.0))
}

// [@ANCHOR: ham_digital_modes:q65_normalise]
fn normalise(d: &mut Dist) -> Dist {
    let mut s = 0.0;
    for v in d.iter_mut() {
        *v = v.max(0.0) + FLOOR;
        s += *v;
    }
    for v in d.iter_mut() {
        *v /= s;
    }
    *d
}

// [@ANCHOR: ham_digital_modes:q65_times]
fn times(a: &Dist, b: &Dist) -> Dist {
    let mut o = [0.0; 64];
    for i in 0..64 {
        o[i] = a[i] * b[i];
    }
    normalise(&mut o)
}

/// The distribution of `w * x` for a distribution of `x`.
// [@ANCHOR: ham_digital_modes:q65_scaled]
fn scaled(p: &Dist, w: u8) -> Dist {
    let mut o = [0.0; 64];
    for x in 0..64u8 {
        o[usize::from(gf_mul(x, w))] = p[usize::from(x)];
    }
    o
}

// [@ANCHOR: ham_digital_modes:q65_argmax]
fn argmax(d: &Dist) -> u8 {
    let mut best = 0;
    for i in 1..64 {
        if d[i] > d[best] {
            best = i;
        }
    }
    best as u8
}

/// Decode 63 received symbols given as likelihoods (row `s` is the distribution over the 64 values of channel symbol `s`, in the order
/// of `encode`'s output: 13 message symbols then 50 check symbols). Runs belief propagation on the code (section 4: check `k` says
/// `c[k] = c[k-1] xor weight[k] * info[input[k]]`, with 15 information symbols of which the last two, the CRC, are not sent and carry no
/// channel evidence), at most `iterations` rounds. Returns the 13 message symbols when the most likely symbols form a code word whose CRC
/// matches (and whose last message symbol has its low bit clear), else `None`.
// [@ANCHOR: q65_decode_symbols]
pub fn decode_symbols(
    like: &[Dist; CODEWORD_SYMBOLS],
    iterations: usize,
) -> Option<[u8; MESSAGE_SYMBOLS]> {
    decode_symbols_spare(like, iterations, false)
}

/// `decode_symbols` that, with `spare_free`, accepts a last message symbol with its low bit set (the Pileup copied bit) instead of
/// requiring it to be clear.
// [@ANCHOR: q65_decode_symbols_spare]
pub fn decode_symbols_spare(
    like: &[Dist; CODEWORD_SYMBOLS],
    iterations: usize,
    spare_free: bool,
) -> Option<[u8; MESSAGE_SYMBOLS]> {
    let uniform = [1.0 / 64.0; 64];
    let mut delta0 = [FLOOR; 64];
    delta0[0] = 1.0;
    let delta0 = normalise(&mut delta0);
    let w: Vec<u8> = CHECK_WEIGHT_LOG
        .iter()
        .map(|&l| EXP[usize::from(l)])
        .collect();
    // Channel evidence: the 15 information symbols, then the 50 checks.
    let mut chan_x = [uniform; 15];
    for i in 0..MESSAGE_SYMBOLS {
        chan_x[i] = normalise(&mut like[i].clone());
    }
    for (v, p) in chan_x[12].iter_mut().enumerate() {
        if v & 1 == 1 && !spare_free {
            *p = FLOOR; // the five-bit last symbol is sent doubled
        }
    }
    chan_x[12] = normalise(&mut chan_x[12].clone());
    let chan_c: Vec<Dist> = (0..50)
        .map(|k| normalise(&mut like[MESSAGE_SYMBOLS + k].clone()))
        .collect();
    // Messages variable -> check: of c[k] to check k (a), of c[k-1] to check k (b), of x to check k. Check -> variable likewise.
    let mut mc_a = vec![uniform; 50];
    let mut mc_b = vec![uniform; 50];
    mc_b[0] = delta0;
    let mut mx = vec![uniform; 50];
    let mut fa = vec![uniform; 50];
    let mut fb = vec![uniform; 50];
    let mut fx = vec![uniform; 50];
    for _ in 0..iterations {
        // Variable updates.
        for k in 0..50 {
            mc_a[k] = if k + 1 < 50 {
                times(&chan_c[k], &fb[k + 1])
            } else {
                chan_c[k]
            };
            if k + 1 < 50 {
                mc_b[k + 1] = times(&chan_c[k], &fa[k]);
            }
            let i = usize::from(CHECK_INPUT[k]);
            let mut m = chan_x[i];
            for k2 in 0..50 {
                if k2 != k && usize::from(CHECK_INPUT[k2]) == i {
                    m = times(&m, &fx[k2]);
                }
            }
            mx[k] = m;
        }
        // Check updates.
        for k in 0..50 {
            let wx = scaled(&mx[k], w[k]);
            fa[k] = xor_conv(&mc_b[k], &wx);
            fb[k] = xor_conv(&mc_a[k], &wx);
            let u = xor_conv(&mc_a[k], &mc_b[k]);
            let mut o = [0.0; 64];
            for x in 0..64u8 {
                o[usize::from(x)] = u[usize::from(gf_mul(x, w[k]))];
            }
            fx[k] = normalise(&mut o);
        }
        // Beliefs and the test for a code word.
        let mut info = [0u8; 15];
        for i in 0..15 {
            let mut b = chan_x[i];
            for k in 0..50 {
                if usize::from(CHECK_INPUT[k]) == i {
                    b = times(&b, &fx[k]);
                }
            }
            info[i] = argmax(&b);
        }
        let mut msg = [0u8; MESSAGE_SYMBOLS];
        msg.copy_from_slice(&info[..MESSAGE_SYMBOLS]);
        if (msg[12] & 1 != 0 && !spare_free) || crc12(&msg) != [info[13], info[14]] {
            continue;
        }
        let code = encode(&msg);
        let agree = (0..50).filter(|&k| {
            let mut b = chan_c[k];
            b = times(&b, &fa[k]);
            if k + 1 < 50 {
                b = times(&b, &fb[k + 1]);
            }
            argmax(&b) == code[MESSAGE_SYMBOLS + k]
        });
        if agree.count() == 50 {
            return Some(msg);
        }
    }
    None
}

/// The 77 message bits (as `ftx::message::pack77` gives them) for 13 message symbols: twelve of six bits, then the top five bits of the
/// last. A message sent with grid field 32373 comes back as 32403 (RR73), as it was sent.
// [@ANCHOR: q65_symbols_to_bits]
pub fn symbols_to_bits(msg: &[u8; MESSAGE_SYMBOLS]) -> [u8; 77] {
    let mut bits = [0u8; 77];
    for s in 0..12 {
        for b in 0..6 {
            bits[s * 6 + b] = (msg[s] >> (5 - b)) & 1;
        }
    }
    for b in 0..5 {
        bits[72 + b] = (msg[12] >> (5 - b)) & 1;
    }
    bits
}

/// Likelihoods of the 63 sent symbols from the 85 rows of tone powers. A tone's likelihood is the Rician one for a tone of unknown phase:
/// proportional to `I0(2 sqrt(S) r / N)` for magnitude `r`, signal power `S` and noise power `N` per tone, estimated from the powers
/// themselves (the sync tone gives signal plus noise; all tones together give the noise).
// [@ANCHOR: q65_symbol_likelihoods]
pub fn symbol_likelihoods(powers: &[[f32; 65]]) -> Option<[Dist; CODEWORD_SYMBOLS]> {
    symbol_likelihoods_periods(&[powers.to_vec()])
}

/// `symbol_likelihoods` for several periods of the same transmission: signal and noise power are estimated from the powers pooled over
/// the periods, and a tone's likelihood is the product over the periods of its Rician likelihood (the sum of the logarithms).
// [@ANCHOR: q65_symbol_likelihoods_periods]
pub fn symbol_likelihoods_periods(periods: &[Vec<[f32; 65]>]) -> Option<[Dist; CODEWORD_SYMBOLS]> {
    if periods.is_empty() || periods.iter().any(|p| p.len() != 85) {
        return None;
    }
    let n_per = periods.len() as f64;
    let all: f64 = periods
        .iter()
        .flatten()
        .flatten()
        .map(|&p| f64::from(p))
        .sum::<f64>()
        / (85.0 * 65.0 * n_per);
    let sync: f64 = periods
        .iter()
        .flat_map(|p| {
            super::SYNC_POSITIONS
                .iter()
                .map(|&q| f64::from(p[q - 1][0]))
        })
        .sum::<f64>()
        / (22.0 * n_per);
    let s = ((sync - all) * 65.0 / 64.0).max(0.0);
    let n = (sync - s).max(s * 1e-4).max(1e-30);
    if s <= 0.0 {
        return None;
    }
    let g = 2.0 * s.sqrt() / n;
    let mut out = [[0.0; 64]; CODEWORD_SYMBOLS];
    let mut next = 0;
    for j in 0..85 {
        if super::SYNC_POSITIONS.contains(&(j + 1)) {
            continue;
        }
        let mut lg = [0.0f64; 64];
        for p in periods {
            for t in 0..64 {
                lg[t] += log_i0(g * f64::from(p[j][t + 1]).sqrt());
            }
        }
        let m = lg.iter().cloned().fold(f64::MIN, f64::max);
        for t in 0..64 {
            out[next][t] = (lg[t] - m).exp();
        }
        next += 1;
    }
    Some(out)
}

/// ln of the modified Bessel function I0.
// [@ANCHOR: ham_digital_modes:q65_log_i0]
fn log_i0(x: f64) -> f64 {
    if x < 3.75 {
        let t = (x / 3.75).powi(2);
        (1.0 + t
            * (3.5156229
                + t * (3.0899424
                    + t * (1.2067492 + t * (0.2659732 + t * (0.0360768 + t * 0.0045813))))))
            .ln()
    } else {
        x - 0.5 * (std::f64::consts::TAU * x).ln()
            + (1.0 + 0.125 / x + 0.0703125 / (x * x) + 0.0732421875 / (x * x * x)).ln()
    }
}

/// Whether the decoded code word's tones really are in the audio: their mean power must be at least 1.5 times the mean over all tones.
/// Flat evidence (silence, leakage) ties every symbol at value 0 and so decodes to the all-zero code word; this refuses it.
// [@ANCHOR: ham_digital_modes:q65_tones_present]
fn tones_present(powers: &[[f32; 65]], msg: &[u8; MESSAGE_SYMBOLS]) -> bool {
    let code = encode(msg);
    let mut next = 0;
    let mut sent = 0.0f64;
    for (j, row) in powers.iter().enumerate() {
        if !super::SYNC_POSITIONS.contains(&(j + 1)) {
            sent += f64::from(row[usize::from(code[next]) + 1]);
            next += 1;
        }
    }
    let all = powers.iter().flatten().map(|&p| f64::from(p)).sum::<f64>() / (85.0 * 65.0);
    sent / CODEWORD_SYMBOLS as f64 >= 1.5 * all
}

// [@ANCHOR: ham_digital_modes_q65_decoded]
/// One decoded transmission.
#[derive(Clone, Debug, PartialEq)]
pub struct Decoded {
    pub bits77: [u8; 77],
    /// Frequency of tone 0, Hz.
    pub f0_hz: f64,
    /// First-symbol time relative to the nominal start, seconds.
    pub dt_s: f64,
    pub sync: f64,
    /// The Pileup "copied last transmission" bit (the spare 78th bit); only ever set when decoding with `Options::pileup`.
    pub copied: bool,
}

// [@ANCHOR: ham_digital_modes_q65_search_params]
/// Where and how to look: the period (15, 30, 60, 120 or 300 s), sub-mode A to E, tone-0 frequency range, and how far the start may be
/// from the nominal one (0.5 s for 15 and 30 s periods, 1 s for longer).
pub struct SearchParams {
    pub period_s: u32,
    pub submode: char,
    pub f_min_hz: f64,
    pub f_max_hz: f64,
    pub dt_max_s: f64,
}

// [@ANCHOR: ham_digital_modes_q65_fading_model]
/// Fading shape of the fast-fading metric: how the energy of a tone spreads over neighbouring bins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FadingModel {
    Gaussian,
    Lorentzian,
}

/// Es/No at which the metric is tuned for Rayleigh and Gaussian channels: 2.8 dB per information bit, 6 bits a symbol, rate 13/63.
const ES_NO_METRIC: f64 = 6.0 * 13.0 / 63.0 * 1.9054607179632475;
/// Symbol time of the 6912-sample symbol the weight tables were made for, seconds.
const TABLE_SYMBOL_S: f64 = 0.576;

/// Likelihoods of the 63 sent symbols under fast fading (Doppler spread comparable to the keying rate), from `bin_energies`' layout
/// (63 symbols of `64 * (2 + m)` bin energies). Each tone's log-likelihood is the sum over the bins around its centre of the bin
/// energy times a weight `h Es/No / (1 + h Es/No) / No`, where `h` are the tap weights of the fading shape for the spread
/// bandwidth `b90ts` (90 % energy bandwidth times symbol time, seconds-Hz) and `Es/No` is the tuned value raised for the spread
/// (8 dB at 240 Hz in 6912-sample-symbol units); `No` follows from the mean of all the energies. `None` for a wrong length, a
/// sub-mode outside A to E or a non-positive `b90ts`.
// [@ANCHOR: q65_symbol_likelihoods_fading]
pub fn symbol_likelihoods_fading(
    energies: &[f32],
    submode: char,
    b90ts: f64,
    model: FadingModel,
) -> Option<[Dist; CODEWORD_SYMBOLS]> {
    let per_tone = super::submode_multiplier(submode)? as usize;
    let per_sym = 64 * (2 + per_tone);
    if energies.len() != per_sym * CODEWORD_SYMBOLS || b90ts <= 0.0 || b90ts.is_nan() {
        return None;
    }
    let b90 = b90ts / TABLE_SYMBOL_S;
    let idx = ((b90.ln() / 1.09f64.ln() - 0.499) as i64).clamp(0, 63) as usize;
    let taps = match model {
        FadingModel::Gaussian => super::fading_tables::GAUSS[idx],
        FadingModel::Lorentzian => super::fading_tables::LORENTZ[idx],
    };
    let es_no = ES_NO_METRIC * 10f64.powf(0.1 * 8.0 * b90.ln() / 240f64.ln());
    let mean = energies.iter().map(|&e| f64::from(e)).sum::<f64>() / energies.len() as f64;
    let noise = mean / (1.0 + es_no / per_sym as f64);
    let weight: Vec<f64> = taps
        .iter()
        .map(|&h| {
            let x = f64::from(h) * es_no;
            x / (1.0 + x) / noise
        })
        .collect();
    let half = taps.len() - 1;
    let mut out = [[0.0; 64]; CODEWORD_SYMBOLS];
    for (n, row) in out.iter_mut().enumerate() {
        let sym = &energies[n * per_sym..(n + 1) * per_sym];
        let mut lg = [0.0f64; 64];
        let mut top = 0.0f64;
        for (t, l) in lg.iter_mut().enumerate() {
            let first = 64 + t * per_tone - half;
            let bins = &sym[first..=first + 2 * half];
            let mut sum = weight[half] * f64::from(bins[half]);
            for j in 0..half {
                sum += weight[j] * (f64::from(bins[j]) + f64::from(bins[2 * half - j]));
            }
            *l = sum;
            top = top.max(sum);
        }
        for (t, v) in row.iter_mut().enumerate() {
            *v = (lg[t] - top).clamp(-85.0, 85.0).exp();
        }
    }
    Some(out)
}

/// Decode every Q65 transmission found in one period of 12 kHz audio: sync search, tone powers, likelihoods, belief propagation. Each
/// distinct message is returned once, strongest first.
// [@ANCHOR: q65_decode_audio]
pub fn decode_audio(audio: &[f32], p: &SearchParams) -> Vec<Decoded> {
    decode_periods(&[audio], p, &Options::default())
}

/// `decode_audio` for a signal with Doppler spread (EME, auroral or ionospheric paths): the likelihoods come from the fast-fading
/// metric (`symbol_likelihoods_fading`) for spread bandwidth `b90ts` and shape `model`.
// [@ANCHOR: q65_decode_audio_fading]
pub fn decode_audio_fading(
    audio: &[f32],
    p: &SearchParams,
    b90ts: f64,
    model: FadingModel,
) -> Vec<Decoded> {
    decode_with(&[audio], p, &[], false, &[], |c, _| {
        let e = super::rx::bin_energies(audio, c.start, c.f0_hz, p.submode, p.period_s)?;
        symbol_likelihoods_fading(&e, p.submode, b90ts, model)
    })
}

/// `decode_audio` with a priori decoding: a candidate the plain decode cannot read is tried again with each mask of `ap_masks(ap)`
/// (CQ, own call, own and his call, RRR, 73, RR73) forbidding the symbol values that contradict the known bits. A message found
/// this way is only accepted if its tones are really in the audio, as for the plain decode.
// [@ANCHOR: q65_decode_audio_ap]
pub fn decode_audio_ap(audio: &[f32], p: &SearchParams, ap: &super::ap::ApContext) -> Vec<Decoded> {
    let o = Options {
        ap: Some(ap),
        pileup: false,
    };
    decode_periods(&[audio], p, &o)
}

/// How much better than chance, in natural-log units over the 63 data symbols, a listed message must score to be reported. A
/// message that was not sent reaches `t` with probability at most `e^-t` (each symbol's probabilities sum to one), so 20 gives
/// about one false report in 100 000 periods even for a list of a thousand messages at twenty candidates.
const LIST_THRESHOLD: f64 = 20.0;

/// The listed message that best explains the symbol probabilities, if it passes `LIST_THRESHOLD`.
// [@ANCHOR: ham_digital_modes:q65_best_listed]
fn best_listed(like: &[Dist; CODEWORD_SYMBOLS], list: &[Listed]) -> Option<[u8; MESSAGE_SYMBOLS]> {
    list.iter()
        .map(|(msg, code)| {
            let score: f64 = like
                .iter()
                .zip(code)
                .map(|(d, &s)| {
                    let total: f64 = d.iter().sum();
                    (64.0 * (d[usize::from(s)] / total).max(FLOOR)).ln()
                })
                .sum();
            (score, msg)
        })
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .filter(|(score, _)| *score > LIST_THRESHOLD)
        .map(|(_, msg)| *msg)
}

/// A listed message's symbols and its codeword.
type Listed = ([u8; MESSAGE_SYMBOLS], [u8; CODEWORD_SYMBOLS]);

/// [`decode_periods`] that also knows what it might hear: a candidate neither the plain nor the a priori decode can read is
/// compared with every message of `expected` (each caller of a DXpedition's or contest's queue, in the forms he might send),
/// which reads several dB deeper than decoding does. Only listed messages can come out that way.
// [@ANCHOR: ham_digital_modes:q65_decode_periods_list]
pub fn decode_periods_list(
    periods: &[&[f32]],
    p: &SearchParams,
    options: &Options,
    expected: &[[u8; 77]],
) -> Vec<Decoded> {
    let masks: Vec<_> = options
        .ap
        .map(|a| super::ap::ap_masks(a).into_iter().map(|m| m.1).collect())
        .unwrap_or_default();
    let list: Vec<Listed> = expected
        .iter()
        .map(|bits| {
            let msg = super::message_symbols_copied(bits, false);
            (msg, super::encode(&msg))
        })
        .collect();
    decode_with(periods, p, &masks, options.pileup, &list, |_, per| {
        symbol_likelihoods_periods(per)
    })
}

// [@ANCHOR: ham_digital_modes_q65_options]
/// What else to try besides the plain decode.
#[derive(Clone, Copy, Debug, Default)]
pub struct Options<'a> {
    /// A priori decoding for these calls (see `decode_audio_ap`).
    pub ap: Option<&'a super::ap::ApContext>,
    /// Pileup: accept the spare 78th bit set and report it in `Decoded::copied`.
    pub pileup: bool,
}

/// Decode Q65 from several periods of the same transmission, repeated: the tone powers at each candidate's time and frequency are
/// averaged over the periods before the likelihoods are made (non-coherent averaging, about 1.5 dB for 4 periods at the threshold),
/// and candidates come from every period, ranked by their sync strength in the averaged powers. One period is `decode_audio`;
/// `options` adds a priori decoding and the Pileup bit. Each distinct message is returned once, strongest first.
// [@ANCHOR: q65_decode_periods]
pub fn decode_periods(periods: &[&[f32]], p: &SearchParams, options: &Options) -> Vec<Decoded> {
    let masks: Vec<_> = options
        .ap
        .map(|a| super::ap::ap_masks(a).into_iter().map(|m| m.1).collect())
        .unwrap_or_default();
    decode_with(periods, p, &masks, options.pileup, &[], |_, per| {
        symbol_likelihoods_periods(per)
    })
}

// [@ANCHOR: ham_digital_modes_q65_ranked]
/// A candidate, its tone powers in each period, and those averaged over the periods.
type Ranked = (super::rx::Candidate, Vec<Vec<[f32; 65]>>, Vec<[f32; 65]>);

/// The search shared by the `decode_` entry points: candidates from the sync search of every period (the same place seen in two periods
/// counts once), the tone powers averaged over the periods, the caller's likelihoods, belief propagation, the tones-present check and
/// the removal of repeats.
// [@ANCHOR: q65_decode_with]
fn decode_with(
    periods: &[&[f32]],
    p: &SearchParams,
    aps: &[super::ap::ApMask],
    spare_free: bool,
    list: &[Listed],
    likelihoods: impl Fn(&super::rx::Candidate, &[Vec<[f32; 65]>]) -> Option<[Dist; CODEWORD_SYMBOLS]>,
) -> Vec<Decoded> {
    let nominal = if p.period_s <= 30 { 0.5 } else { 1.0 };
    let Some(nsps) = super::samples_per_symbol(p.period_s) else {
        return Vec::new();
    };
    let baud = 12_000.0 / nsps as f64;
    let mut cands: Vec<super::rx::Candidate> = Vec::new();
    for audio in periods {
        for c in find_candidates(
            audio, p.period_s, p.submode, p.f_min_hz, p.f_max_hz, nominal, p.dt_max_s, 0.15, 20,
        ) {
            let same = |o: &super::rx::Candidate| {
                (o.f0_hz - c.f0_hz).abs() < baud / 2.0
                    && (o.start - c.start).abs() < (nsps / 4) as i64
            };
            if !cands.iter().any(same) {
                cands.push(c);
            }
        }
    }
    // Powers averaged over the periods; with several periods, rank by the sync strength of the averaged powers.
    let mut ranked: Vec<Ranked> = Vec::new();
    for mut c in cands {
        let per: Vec<Vec<[f32; 65]>> = periods
            .iter()
            .filter_map(|audio| symbol_powers(audio, c.start, c.f0_hz, p.submode, p.period_s))
            .collect();
        if per.is_empty() {
            continue;
        }
        let mut powers = per[0].clone();
        for other in &per[1..] {
            for (a, b) in powers.iter_mut().zip(other) {
                for (x, y) in a.iter_mut().zip(b) {
                    *x += *y;
                }
            }
        }
        let n = per.len() as f32;
        for row in powers.iter_mut() {
            for x in row.iter_mut() {
                *x /= n;
            }
        }
        if per.len() > 1 {
            let t0: Vec<f32> = powers.iter().map(|r| r[0]).collect();
            c.sync = super::rx::sync_strength(&t0);
        }
        ranked.push((c, per, powers));
    }
    ranked.sort_by(|a, b| b.0.sync.total_cmp(&a.0.sync));
    let mut out: Vec<Decoded> = Vec::new();
    for (c, per, powers) in ranked {
        let Some(like) = likelihoods(&c, &per) else {
            continue;
        };
        // The plain decode first, then each a priori mask in turn, then the expected messages.
        let decoded = decode_symbols_spare(&like, 50, spare_free)
            .or_else(|| {
                aps.iter().find_map(|m| {
                    decode_symbols_spare(&super::ap::apply_ap(&like, m), 50, spare_free)
                })
            })
            .filter(|msg| tones_present(&powers, msg));
        // A listed message needs no tone check: its threshold is the guard.
        let Some(msg) = decoded.or_else(|| best_listed(&like, list)) else {
            continue;
        };
        let bits77 = symbols_to_bits(&msg);
        if out.iter().any(|d| d.bits77 == bits77) {
            continue;
        }
        out.push(Decoded {
            bits77,
            f0_hz: c.f0_hz,
            dt_s: c.start as f64 / 12_000.0 - nominal,
            sync: c.sync,
            copied: msg[12] & 1 == 1,
        });
    }
    out
}
