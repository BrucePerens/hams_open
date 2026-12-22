// SPDX-License-Identifier: AGPL-3.0-or-later
//! The convolutional code and interleaver JT9 and JT4 share (docs/references/JT9_SPEC.md sections 2 and 3): 72 message bits and 31 zero
//! bits, constraint length 32, rate 1/2, then a bit-reversal interleave. Own implementation from the spec; WSJT-X is a test oracle only.

/// Generator polynomials of the rate 1/2, constraint length 32 code.
const POLY: [u32; 2] = [0xF2D0_5351, 0xE461_3C47];

/// The 206 code bits for 12 message symbols (six bits each, most significant first), followed by 31 zero bits as encoder input.
// [@ANCHOR: jt_code_convolutional_encode]
pub fn convolutional_encode(message: &[u8; 12]) -> [u8; 206] {
    let mut state = 0u32;
    let mut out = [0u8; 206];
    let mut k = 0;
    for n in 0..103 {
        let bit = if n < 72 {
            (message[n / 6] >> (5 - n % 6)) & 1
        } else {
            0
        };
        state = (state << 1) | u32::from(bit);
        for p in POLY {
            out[k] = ((state & p).count_ones() & 1) as u8;
            k += 1;
        }
    }
    out
}

/// Positions the interleaver sends bit `i` to: the 8-bit bit-reversals of 0..=255 that are below 206, in order.
// [@ANCHOR: ham_digital_modes:jt_code_interleave_map]
fn interleave_map() -> [usize; 206] {
    let mut map = [0usize; 206];
    let mut k = 0;
    for i in 0..256u32 {
        let n = (i as u8).reverse_bits() as usize;
        if n <= 205 {
            map[k] = n;
            k += 1;
        }
    }
    map
}

/// Reorder the 206 code bits for transmission: bit `i` goes to the position `interleave_map()[i]`.
// [@ANCHOR: jt_code_interleave]
pub fn interleave(bits: &[u8; 206]) -> [u8; 206] {
    let map = interleave_map();
    let mut out = [0u8; 206];
    for (i, &b) in bits.iter().enumerate() {
        out[map[i]] = b;
    }
    out
}

/// The 206 transmitted bits for 12 message symbols: encoded, then interleaved.
// [@ANCHOR: jt_code_encode_bits]
pub fn encode_bits(message: &[u8; 12]) -> [u8; 206] {
    interleave(&convolutional_encode(message))
}

/// Put per-bit values received in transmission order back into encoder order: the inverse of [`interleave`] for soft values.
// [@ANCHOR: jt_code_deinterleave_llr]
pub fn deinterleave_llr(received: &[f32; 206]) -> [f32; 206] {
    let map = interleave_map();
    std::array::from_fn(|i| received[map[i]])
}
