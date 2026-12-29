// SPDX-License-Identifier: AGPL-3.0-or-later

//! 4FSK modulator for DMR at the baseband level (ETSI TS 102 361-1): 4800 symbols per second, two bits per symbol,
//! deviation +1944, +648, -648, -1944 Hz for the dibits 01, 00, 10, 11, square root raised cosine pulses with roll-off
//! 0.2. A 30 ms slot is 144 symbol times: a burst of 132 symbols, then 12 of guard. The output is the wanted frequency
//! deviation in hertz, to drive an FM modulator. Our own code written from the open standard. Tested in software only,
//! never against a real radio; this module keys no transmitter.

use crate::dmr_demod::dmr_dibit_level;
use crate::ysf_c4fm::rrc_shape;

/// Hertz of deviation per symbol level: the outer levels (3) are 1944 Hz.
const HZ_PER_LEVEL: f32 = 648.0;
const BURST_SYMBOLS: usize = 132;
const SLOT_SYMBOLS: usize = 144;

/// The baseband for consecutive 30 ms `slots` (`None` is a slot with nothing sent: zero deviation), at `sample_rate` Hz
/// (at least 2 samples per symbol; empty below that), in hertz of deviation. Symbol `k` of slot `s` is centred at sample
/// `(144 * s + k + 4) * sample_rate / 4800`. A simplex (direct mode) transmitter fills every other slot.
// [@ANCHOR: ham_digital_modes:dmr_modulate]
pub fn dmr_modulate(slots: &[Option<[u8; 33]>], sample_rate: f32) -> Vec<f32> {
    let sps = sample_rate / 4800.0;
    if sps < 2.0 || slots.is_empty() {
        return Vec::new();
    }
    let mut values = vec![0.0; slots.len() * SLOT_SYMBOLS];
    for (slot, burst) in values
        .as_chunks_mut::<SLOT_SYMBOLS>()
        .0
        .iter_mut()
        .zip(slots)
    {
        if let Some(b) = burst {
            for (k, v) in slot.iter_mut().take(BURST_SYMBOLS).enumerate() {
                *v = dmr_dibit_level(b[k / 4] >> (6 - 2 * (k % 4))) * HZ_PER_LEVEL;
            }
        }
    }
    rrc_shape(&values, sps)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ysf_c4fm::matched_filter;

    // Tests [@ANCHOR: ham_digital_modes:dmr_modulate]
    // Tests [@ANCHOR: ham_digital_modes:c4fm_rrc_shape]
    #[test]
    fn symbol_centres_carry_the_standard_deviations_after_the_receive_filter() {
        // 0x1B is the dibits 00 01 10 11.
        let x = matched_filter(&dmr_modulate(&[Some([0x1B; 33]), None], 48000.0), 10.0);
        for (k, hz) in [648.0, 1944.0, -648.0, -1944.0].iter().enumerate() {
            // Symbol 40 starts a repeat of the pattern, well clear of the burst's edges.
            let got = x[(40 + k + 4) * 10];
            assert!((got - hz).abs() < 60.0, "symbol {k}: {got}");
        }
        // The middle of the empty slot is silent.
        assert!(x[(144 + 72 + 4) * 10].abs() < 1.0);
    }

    #[test]
    fn nothing_to_send_or_too_low_a_rate_gives_nothing() {
        assert!(dmr_modulate(&[], 48000.0).is_empty());
        assert!(dmr_modulate(&[Some([0; 33])], 9000.0).is_empty());
    }
}
