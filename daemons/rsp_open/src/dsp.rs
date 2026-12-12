// SPDX-License-Identifier: AGPL-3.0-or-later
//! Small DSP helpers for tests and examples: radix-2 FFT and averaged power spectra.

use crate::stream::IqI16;
use std::f64::consts::PI;

/// In-place radix-2 FFT over (re, im) pairs; `n` must be a power of two.
pub fn fft(re: &mut [f64], im: &mut [f64]) {
    // [@ANCHOR: rsp_dsp_fft]
    let n = re.len();
    assert!(n.is_power_of_two() && im.len() == n);
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -2.0 * PI / len as f64;
        let (wr, wi) = (ang.cos(), ang.sin());
        for start in (0..n).step_by(len) {
            let (mut cr, mut ci) = (1.0, 0.0);
            for k in 0..len / 2 {
                let a = start + k;
                let b = a + len / 2;
                let tr = re[b] * cr - im[b] * ci;
                let ti = re[b] * ci + im[b] * cr;
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
                let ncr = cr * wr - ci * wi;
                ci = cr * wi + ci * wr;
                cr = ncr;
            }
        }
        len <<= 1;
    }
}

/// Averaged power spectrum (Hann window, DC removed), FFT-shifted so that bin `n/2` is 0 Hz.
/// Returns power in dB relative to full scale (a full-scale complex tone reads about 0 dB).
pub fn power_spectrum_db(x: &[IqI16], n: usize) -> Vec<f64> {
    // [@ANCHOR: rsp_dsp_power_spectrum_db]
    assert!(n.is_power_of_two() && x.len() >= n);
    let (mi, mq) = x
        .iter()
        .fold((0.0, 0.0), |(a, b), s| (a + s.i as f64, b + s.q as f64));
    let (mi, mq) = (mi / x.len() as f64, mq / x.len() as f64);
    let win: Vec<f64> = (0..n)
        .map(|k| 0.5 - 0.5 * (2.0 * PI * k as f64 / n as f64).cos())
        .collect();
    let wsum: f64 = win.iter().sum();
    let mut acc = vec![0.0f64; n];
    let segs = x.len() / n;
    let (mut re, mut im) = (vec![0.0; n], vec![0.0; n]);
    for s in 0..segs {
        for k in 0..n {
            let v = x[s * n + k];
            re[k] = (v.i as f64 - mi) / 32768.0 * win[k];
            im[k] = (v.q as f64 - mq) / 32768.0 * win[k];
        }
        fft(&mut re, &mut im);
        for k in 0..n {
            acc[k] += re[k] * re[k] + im[k] * im[k];
        }
    }
    (0..n)
        .map(|k| {
            let p = acc[(k + n / 2) % n] / segs as f64 / (wsum * wsum);
            10.0 * (p.max(1e-30)).log10()
        })
        .collect()
}

/// Median of a slice.
pub fn median(v: &[f64]) -> f64 {
    // [@ANCHOR: rsp_dsp_median]
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    s[s.len() / 2]
}

/// Strongest bin within `half_width_hz` of `offset_hz`, ignoring `exclude_dc_hz` around 0 Hz.
/// Returns (offset of the peak in Hz, level dB, level over the spectrum median dB).
pub fn peak_near(
    spec_db: &[f64],
    fs: f64,
    offset_hz: f64,
    half_width_hz: f64,
    exclude_dc_hz: f64,
) -> (f64, f64, f64) {
    // [@ANCHOR: rsp_dsp_peak_near]
    let n = spec_db.len();
    let bin = fs / n as f64;
    let floor = median(spec_db);
    let mut best = (0.0, f64::NEG_INFINITY);
    for (k, &p) in spec_db.iter().enumerate() {
        let f = (k as f64 - (n / 2) as f64) * bin;
        if (f - offset_hz).abs() <= half_width_hz && f.abs() >= exclude_dc_hz && p > best.1 {
            best = (f, p);
        }
    }
    (best.0, best.1, best.1 - floor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    // Tests [@ANCHOR: rsp_dsp_fft]
    // Tests [@ANCHOR: rsp_dsp_power_spectrum_db]
    // Tests [@ANCHOR: rsp_dsp_peak_near]
    // Tests [@ANCHOR: rsp_dsp_median]
    fn tone_lands_in_right_bin() {
        let fs = 2e6;
        let f0 = 250_000.0;
        let x: Vec<IqI16> = (0..8192)
            .map(|k| {
                let ph = 2.0 * PI * f0 * k as f64 / fs;
                IqI16 {
                    i: (8000.0 * ph.cos()) as i16,
                    q: (8000.0 * ph.sin()) as i16,
                }
            })
            .collect();
        let s = power_spectrum_db(&x, 1024);
        let (f, _, over) = peak_near(&s, fs, 0.0, 1e6, 5e3);
        assert!((f - f0).abs() < 2.0 * fs / 1024.0, "{f}");
        assert!(over > 60.0);
        // A negative-frequency tone (Q inverted).
        let y: Vec<IqI16> = x.iter().map(|s| IqI16 { i: s.i, q: -s.q }).collect();
        let s = power_spectrum_db(&y, 1024);
        let (f, _, _) = peak_near(&s, fs, 0.0, 1e6, 5e3);
        assert!((f + f0).abs() < 2.0 * fs / 1024.0, "{f}");
    }

    fn naive_dft(re: &[f64], im: &[f64]) -> (Vec<f64>, Vec<f64>) {
        let n = re.len();
        let (mut or, mut oi) = (vec![0.0; n], vec![0.0; n]);
        for k in 0..n {
            for t in 0..n {
                let a = -2.0 * PI * (k * t) as f64 / n as f64;
                or[k] += re[t] * a.cos() - im[t] * a.sin();
                oi[k] += re[t] * a.sin() + im[t] * a.cos();
            }
        }
        (or, oi)
    }

    #[test]
    // Tests [@ANCHOR: rsp_dsp_fft]
    fn fft_matches_naive_dft_and_impulse_is_flat() {
        let mut re: Vec<f64> = (0..16).map(|k| ((k * 7 + 3) % 11) as f64 - 5.0).collect();
        let mut im: Vec<f64> = (0..16).map(|k| ((k * 5 + 1) % 9) as f64 - 4.0).collect();
        let (er, ei) = naive_dft(&re, &im);
        fft(&mut re, &mut im);
        for k in 0..16 {
            assert!(
                (re[k] - er[k]).abs() < 1e-9 && (im[k] - ei[k]).abs() < 1e-9,
                "bin {k}"
            );
        }
        let (mut r, mut i) = (vec![0.0; 8], vec![0.0; 8]);
        r[0] = 1.0;
        fft(&mut r, &mut i);
        assert!(r.iter().all(|v| (v - 1.0).abs() < 1e-12));
        assert!(i.iter().all(|v| v.abs() < 1e-12));
        // Length 1 is the identity.
        let (mut r, mut i) = (vec![2.5], vec![-1.0]);
        fft(&mut r, &mut i);
        assert_eq!((r[0], i[0]), (2.5, -1.0));
    }

    #[test]
    #[should_panic]
    // Tests [@ANCHOR: rsp_dsp_fft]
    fn fft_rejects_non_power_of_two() {
        fft(&mut [0.0; 6], &mut [0.0; 6]);
    }

    #[test]
    // Tests [@ANCHOR: rsp_dsp_median]
    fn median_is_order_independent_upper_middle() {
        assert_eq!(median(&[5.0]), 5.0);
        assert_eq!(median(&[9.0, 1.0, 5.0]), 5.0);
        assert_eq!(median(&[4.0, 1.0, 3.0, 2.0]), 3.0);
        let v = [3.0, -1.0, 7.0, 2.0, 2.0];
        assert_eq!(median(&v), 2.0);
        assert_eq!(v, [3.0, -1.0, 7.0, 2.0, 2.0], "input untouched");
    }

    #[test]
    // Tests [@ANCHOR: rsp_dsp_power_spectrum_db]
    fn full_scale_tone_reads_near_zero_db_and_dc_is_removed() {
        let n = 1024;
        // Bin-centred full-scale tone at +n/8 bins plus a large DC offset.
        let x: Vec<IqI16> = (0..4 * n)
            .map(|k| {
                let ph = 2.0 * PI * (n / 8) as f64 * k as f64 / n as f64;
                IqI16 {
                    i: (32000.0 * ph.cos()) as i16 / 2 + 8000,
                    q: (32000.0 * ph.sin()) as i16 / 2 - 6000,
                }
            })
            .collect();
        let s = power_spectrum_db(&x, n);
        assert_eq!(s.len(), n);
        let k = n / 2 + n / 8;
        let peak = s.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        assert_eq!(s[k], peak);
        // Half-scale amplitude: about -6 dB.
        assert!((peak + 6.0).abs() < 0.5, "{peak}");
        // DC removed: the 0 Hz bin is far below the tone.
        assert!(s[n / 2] < peak - 60.0, "dc {}", s[n / 2]);
        // Silence floors at -300 dB instead of -inf.
        let z = vec![IqI16 { i: 0, q: 0 }; n];
        assert!(power_spectrum_db(&z, n).iter().all(|v| *v == -300.0));
    }

    #[test]
    // Tests [@ANCHOR: rsp_dsp_peak_near]
    fn peak_near_honours_window_and_dc_exclusion() {
        // 8 bins at fs=8 Hz: bin k is (k-4) Hz.
        let mut s = vec![-80.0; 8];
        s[4] = -10.0; // 0 Hz
        s[6] = -30.0; // +2 Hz
        s[1] = -20.0; // -3 Hz
                      // DC excluded, window around 0 +-2.5 Hz: the +2 Hz bin wins over DC.
        let (f, p, over) = peak_near(&s, 8.0, 0.0, 2.5, 0.5);
        assert_eq!((f, p), (2.0, -30.0));
        assert_eq!(over, -30.0 - median(&s));
        // Window centred on -3 Hz only sees that bin.
        assert_eq!(peak_near(&s, 8.0, -3.0, 0.4, 0.0).0, -3.0);
        // Nothing in the window: no peak.
        let (_, p, _) = peak_near(&s, 8.0, 3.5, 0.2, 0.0);
        assert_eq!(p, f64::NEG_INFINITY);
    }
}
