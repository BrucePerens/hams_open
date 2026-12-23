//! Reed-Solomon (12, 9) of the DMR full link control (ETSI TS 102 361-1): 9 bytes of link control and 3 parity bytes over
//! GF(256) (field polynomial 0x11d, generator roots alpha^1..alpha^3). The parity bytes are sent XOR a mask that tells the
//! kind of burst. Our own code written from the open standard; no third-party code is copied.

use crate::dmr_fec::DmrFecUncorrectable;

/// Mask of the parity bytes in a voice link control header burst.
pub const RS129_MASK_VOICE_LC_HEADER: u8 = 0x96;
/// Mask of the parity bytes in a terminator with link control burst.
pub const RS129_MASK_TERMINATOR_LC: u8 = 0x99;
/// Mask of the parity bytes in a privacy indicator header burst.
pub const RS129_MASK_PI_HEADER: u8 = 0x69;

fn gf_tables() -> &'static ([u8; 255], [u8; 256]) {
    static T: std::sync::OnceLock<([u8; 255], [u8; 256])> = std::sync::OnceLock::new();
    T.get_or_init(build_tables)
}

// [@ANCHOR: ham_digital_modes:dmr_rs_build_tables]
fn build_tables() -> ([u8; 255], [u8; 256]) {
    let (mut exp, mut log) = ([0u8; 255], [0u8; 256]);
    let mut x = 1u16;
    for (i, e) in exp.iter_mut().enumerate() {
        *e = x as u8;
        log[x as usize] = i as u8;
        x <<= 1;
        if x & 0x100 != 0 {
            x ^= 0x11d;
        }
    }
    (exp, log)
}

// [@ANCHOR: ham_digital_modes:dmr_rs_mul]
fn mul(a: u8, b: u8) -> u8 {
    if a == 0 || b == 0 {
        return 0;
    }
    let (exp, log) = gf_tables();
    exp[(log[a as usize] as usize + log[b as usize] as usize) % 255]
}

/// The three parity bytes (unmasked) for 9 bytes of link control: the remainder of the message times x^3 divided by
/// x^3 + 14 x^2 + 56 x + 64.
// [@ANCHOR: ham_digital_modes:dmr_rs129_parity]
pub fn dmr_rs129_parity(lc: &[u8; 9]) -> [u8; 3] {
    const G: [u8; 3] = [14, 56, 64];
    let mut r = [0u8; 3];
    for &b in lc {
        let f = b ^ r[0];
        r = [r[1] ^ mul(G[0], f), r[2] ^ mul(G[1], f), mul(G[2], f)];
    }
    r
}

/// The 9 link control bytes of a received 12 byte word (9 data, 3 parity XOR `mask`), correcting one wrong byte; the number of
/// corrected bytes (0 or 1) comes with it. `DmrFecUncorrectable` when two or more bytes are wrong.
// [@ANCHOR: ham_digital_modes:dmr_rs129_decode]
pub fn dmr_rs129_decode(word: &[u8; 12], mask: u8) -> Result<([u8; 9], u8), DmrFecUncorrectable> {
    let mut w = *word;
    for b in &mut w[9..] {
        *b ^= mask;
    }
    let (exp, log) = gf_tables();
    // Syndromes S_j = w(alpha^j) for j = 1..3, the first byte being the highest power.
    let s: [u8; 3] =
        std::array::from_fn(|j| w.iter().fold(0u8, |acc, &b| mul(acc, exp[j + 1]) ^ b));
    let mut out = [0u8; 9];
    if s == [0, 0, 0] {
        out.copy_from_slice(&w[..9]);
        return Ok((out, 0));
    }
    // One error e at locator X: S1 = eX, S2 = eX^2, S3 = eX^3.
    if s.contains(&0) || mul(s[1], s[1]) != mul(s[0], s[2]) {
        return Err(DmrFecUncorrectable);
    }
    let x = (log[s[1] as usize] as usize + 255 - log[s[0] as usize] as usize) % 255;
    let pos = 11usize.checked_sub(x).ok_or(DmrFecUncorrectable)?;
    let e = exp[(2 * log[s[0] as usize] as usize + 255 - log[s[1] as usize] as usize) % 255];
    w[pos] ^= e;
    out.copy_from_slice(&w[..9]);
    Ok((out, 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Link control bytes and the parity bytes the open MMDVM Reed-Solomon encoder gives for them.
    const VECTORS: [([u8; 9], [u8; 3]); 6] = [
        ([0; 9], [0, 0, 0]),
        (
            [0x00, 0x10, 0x20, 0x00, 0x54, 0x31, 0x5a, 0x3c, 0x00],
            [0xcd, 0x27, 0xbc],
        ),
        ([1, 2, 3, 4, 5, 6, 7, 8, 9], [0xbc, 0x70, 0x1f]),
        ([0xff; 9], [0xd9, 0xb0, 0x13]),
        ([0x80, 0, 0, 0, 0, 0, 0, 0, 1], [0xa8, 0x40, 0x3f]),
        ([0, 0, 0, 0, 0, 0, 0, 0, 1], [0x0e, 0x38, 0x40]),
    ];

    // Tests [@ANCHOR: ham_digital_modes:dmr_rs129_parity]
    #[test]
    fn the_parity_matches_the_open_mmdvm_encoder() {
        for (lc, parity) in VECTORS {
            assert_eq!(dmr_rs129_parity(&lc), parity, "{lc:02x?}");
        }
    }

    fn word(lc: [u8; 9], mask: u8) -> [u8; 12] {
        let p = dmr_rs129_parity(&lc);
        let mut w = [0u8; 12];
        w[..9].copy_from_slice(&lc);
        for i in 0..3 {
            w[9 + i] = p[i] ^ mask;
        }
        w
    }

    // Tests [@ANCHOR: ham_digital_modes:dmr_rs129_decode]
    #[test]
    fn any_one_wrong_byte_is_corrected_and_two_are_refused() {
        for (lc, _) in VECTORS {
            let w = word(lc, RS129_MASK_VOICE_LC_HEADER);
            assert_eq!(
                dmr_rs129_decode(&w, RS129_MASK_VOICE_LC_HEADER),
                Ok((lc, 0))
            );
            for i in 0..12 {
                for e in [1u8, 0x80, 0xa7, 0xff] {
                    let mut bad = w;
                    bad[i] ^= e;
                    assert_eq!(
                        dmr_rs129_decode(&bad, RS129_MASK_VOICE_LC_HEADER),
                        Ok((lc, 1)),
                        "byte {i} error {e:02x}"
                    );
                }
            }
            let mut bad = w;
            bad[1] ^= 0x31;
            bad[7] ^= 0x44;
            assert_eq!(
                dmr_rs129_decode(&bad, RS129_MASK_VOICE_LC_HEADER),
                Err(DmrFecUncorrectable)
            );
        }
    }

    #[test]
    fn the_mask_must_match_the_burst_kind() {
        let w = word([1, 2, 3, 4, 5, 6, 7, 8, 9], RS129_MASK_TERMINATOR_LC);
        assert!(dmr_rs129_decode(&w, RS129_MASK_TERMINATOR_LC).is_ok());
        assert_eq!(
            dmr_rs129_decode(&w, RS129_MASK_PI_HEADER),
            Err(DmrFecUncorrectable)
        );
    }

    #[test]
    fn the_link_control_of_a_published_terminator_burst_has_its_parity_masked_with_0x99() {
        // The decoded BPTC block of the MMDVM firmware "Terminator with LC, empty" burst: nine zero bytes, then 0x99 x 3.
        let w = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0x99, 0x99, 0x99];
        assert_eq!(
            dmr_rs129_decode(&w, RS129_MASK_TERMINATOR_LC),
            Ok(([0; 9], 0))
        );
    }

    // Tests [@ANCHOR: ham_digital_modes:dmr_rs_build_tables]
    #[test]
    fn the_field_tables_walk_all_255_nonzero_elements() {
        let (exp, log) = build_tables();
        assert_eq!((exp[0], exp[7], exp[8]), (1, 0x80, 0x1d));
        let mut seen = [false; 256];
        for (i, &e) in exp.iter().enumerate() {
            assert!(!seen[e as usize] && e != 0, "alpha is primitive");
            seen[e as usize] = true;
            assert_eq!(log[e as usize] as usize, i);
        }
    }

    // Tests [@ANCHOR: ham_digital_modes:dmr_rs_mul]
    #[test]
    fn multiplication_is_the_field_product() {
        assert_eq!(mul(2, 0x80), 0x1d);
        assert_eq!(mul(0, 77), 0);
        for a in 1..=255u8 {
            assert_eq!(mul(a, 1), a);
            assert_eq!(mul(a, 3), mul(3, a));
            assert_eq!(mul(a, 3), a ^ mul(a, 2), "3 = 2 + 1");
        }
    }
}
