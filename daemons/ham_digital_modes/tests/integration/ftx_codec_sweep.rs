// SPDX-License-Identifier: AGPL-3.0-or-later
//! Table-wide and range-edge coverage of the shared FT8/FT4 77-bit codec against WSJT-X (the
//! oracle, tools/ftx_oracle/gen_sweep.py): every Field Day section and class, every RTTY Roundup
//! multiplier, DXpedition reports, EU VHF serial edges, telemetry edges, hashed and nonstandard
//! calls. Plus oracle-free round trips of random bit patterns of every message type.
use ham_digital_modes::ftx::hash::Hashes;
use ham_digital_modes::ftx::message::unpack77_with;
use ham_digital_modes::ftx::{pack77, unpack77};

const BAD: &str = "*** bad message ***";

fn lines() -> Vec<Vec<&'static str>> {
    include_str!("../ftx_data/oracle_sweep.txt")
        .lines()
        .map(|l| l.split('|').collect())
        .collect()
}

fn bits_of(s: &str) -> [u8; 77] {
    let mut b = [0u8; 77];
    for (d, c) in b.iter_mut().zip(s.bytes()) {
        *d = c - b'0';
    }
    b
}

#[test]
// Tests [@ANCHOR: ftx_pack77]
fn sweep_packs_bit_for_bit_like_wsjtx() {
    let all = lines();
    assert!(all.len() > 600);
    let mut wrong = vec![];
    for f in &all {
        if f[1] == BAD {
            continue;
        }
        if pack77(f[0]) != Some(bits_of(f[2])) {
            wrong.push(f[0]);
        }
    }
    assert!(
        wrong.is_empty(),
        "{} differ, first: {:?}",
        wrong.len(),
        &wrong[..wrong.len().min(10)]
    );
}

#[test]
// Tests [@ANCHOR: ftx_unpack77_with]
fn sweep_unpacks_to_the_text_wsjtx_sends() {
    let mut wrong = vec![];
    for f in lines() {
        if f[1] == BAD {
            continue;
        }
        let mut h = Hashes::default();
        for w in f[0].split(' ') {
            h.save(w);
        }
        if unpack77_with(&bits_of(f[2]), &mut h).as_deref() != Some(f[1]) {
            wrong.push(f[0]);
        }
    }
    assert!(
        wrong.is_empty(),
        "{} differ, first: {:?}",
        wrong.len(),
        &wrong[..wrong.len().min(10)]
    );
}

#[test]
// Tests [@ANCHOR: ftx_pack77]
fn sweep_messages_wsjtx_refuses_do_not_come_back_valid() {
    let bad: Vec<_> = lines().into_iter().filter(|f| f[1] == BAD).collect();
    assert!(bad.len() >= 40);
    for f in bad {
        assert!(
            pack77(f[0]).and_then(|b| unpack77(&b)).is_none(),
            "{} must not come out as a valid message",
            f[0]
        );
    }
}

/// Every (i3, n3) type but DXpedition and EU VHF (their calls are always hashes, covered by the sweep): random bits that unpack to text pack back to the same text (and bits).
#[test]
// Tests [@ANCHOR: ftx_pack77]
// Tests [@ANCHOR: ftx_unpack77]
fn random_bits_of_every_type_survive_unpack_then_pack() {
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut rnd = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let types: [(u8, u8, &str); 7] = [
        (0, 0, "free text"),
        (0, 3, "field day"),
        (0, 4, "field day"),
        (0, 5, "telemetry"),
        (1, 0, "standard"),
        (3, 0, "rtty"),
        (4, 0, "nonstandard"),
    ];
    for (i3, n3, name) in types {
        let (mut seen, mut packed, mut same) = (0, 0, 0);
        for _ in 0..3000 {
            let mut b = [0u8; 77];
            for v in b.iter_mut() {
                *v = (rnd() >> 33 & 1) as u8;
            }
            let tag: u32 = if i3 == 0 {
                (n3 << 3) | i3
            } else {
                (((rnd() % 8) as u8) << 3) | i3
            } as u32;
            for k in 0..3 {
                b[71 + k] = ((tag >> (5 - k)) & 1) as u8;
                b[74 + k] = ((tag >> (2 - k)) & 1) as u8;
            }
            let mut h = Hashes::default();
            let Some(text) = unpack77_with(&b, &mut h) else {
                continue;
            };
            // Hashed calls the table does not know cannot be packed back.
            if text.contains("<...>") {
                continue;
            }
            // Free text may hold runs of blanks, which the text form (single-spaced) cannot.
            if text.contains("  ") {
                continue;
            }
            seen += 1;
            // Calls the unpacker shows may be ones the packer refuses (as WSJT-X's does: it
            // unpacks any bit pattern but only packs well-formed calls); the rest must come
            // back as the same message and, bar free text (blank padding), the same bits.
            let Some(p) = pack77(&text) else { continue };
            packed += 1;
            assert_eq!(
                unpack77(&p).as_deref(),
                Some(text.as_str()),
                "{name}: {text}"
            );
            // Only canonical call fields: under 38^11, blanks only after the call (the unpacker
            // also shows leading and inner blanks, which the packer never writes).
            if i3 == 4 {
                let mut n = b[12..70].iter().fold(0u64, |n, &d| n << 1 | d as u64);
                let mut digits = [0u64; 11];
                for d in digits.iter_mut().rev() {
                    *d = n % 38;
                    n /= 38;
                }
                let used = digits.iter().rposition(|&d| d != 0).map_or(0, |i| i + 1);
                if n != 0 || digits[..used].contains(&0) {
                    packed -= 1;
                    continue;
                }
            }
            // A nonstandard CQ has no other call: its hash, flip and report bits carry nothing.
            let free = i3 == 4 && text.starts_with("CQ ");
            let keep = |x: &[u8; 77]| -> Vec<u8> {
                (0..77)
                    .filter(|&i| !free || !(i < 12 || (70..74).contains(&i)))
                    .map(|i| x[i])
                    .collect()
            };
            same += (keep(&p) == keep(&b)) as usize;
        }
        assert!(seen > 100, "{name}: only {seen} valid patterns");
        if i3 != 0 || n3 != 0 {
            // Not every pattern is canonical (report codes above 62, unused CQ letter layouts, calls
            // that pack as another type): the unpacker shows them, the packer never emits them.
            assert!(
                same * 100 >= packed * 95,
                "{name}: only {same}/{packed} repack to the same bits"
            );
            assert!(
                packed * 100 >= seen * 60,
                "{name}: only {packed}/{seen} repack"
            );
        }
    }
}
