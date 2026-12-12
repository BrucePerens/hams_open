//! Decode-path robustness: hostile soft bits (inf/NaN/huge, erasures, inverted polarity) into the
//! turbo frame decoder, and the HF frame parsers on every truncation of a valid frame.

mod common;

use common::{Rng, random_frame};
use xara_phy::crc::crc_ok;
use xara_phy::decode::FrameDecoder;
use xara_phy::hf::frame::{Control, Header, TERMINATOR, build_frame, payload_capacity, term_marker};
use xara_phy::hf::level::Bandwidth;
use xara_phy::hf::tx::Modulator;

fn shape(d: &FrameDecoder, rec: xara_phy::hf::level::Record) -> (usize, usize) {
    let l = d.bw.level(rec);
    (l.frame_bytes() as usize, d.tables[rec.index()].chan.len())
}

#[test]
fn non_finite_and_huge_llrs_never_panic_and_never_pass_crc_by_accident() {
    let mut rng = Rng::new(11);
    let odd = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300, -1e300, 0.0, -0.0, f64::MIN_POSITIVE];
    for bw in Bandwidth::ALL {
        let d = FrameDecoder::new(bw);
        for rec in bw.levels() {
            let (fb, n) = shape(&d, rec);
            let mut llr: Vec<f64> = (0..n).map(|i| odd[(i + rng.gauss().abs() as usize) % odd.len()]).collect();
            let out = d.decode(rec, &llr);
            assert_eq!(out.bytes.len(), fb, "{bw:?} {rec}");
            assert_eq!(out.ok, crc_ok(&out.bytes));
            llr.fill(f64::NAN);
            let out = d.decode(rec, &llr);
            assert_eq!(out.bytes.len(), fb);
            llr.fill(0.0);
            let out = d.decode(rec, &llr);
            assert_eq!(out.bytes.len(), fb);
        }
    }
}

#[test]
fn erased_burst_and_inverted_polarity_do_not_yield_wrong_good_frames() {
    let mut rng = Rng::new(12);
    let bw = Bandwidth::Hz2300;
    let m = Modulator::new(bw);
    let d = FrameDecoder::new(bw);
    for rec in bw.levels() {
        let frame = random_frame(&mut rng, bw.level(rec).frame_bytes() as usize);
        let tx = m.encode(rec, &frame);
        let clean: Vec<f64> = tx.iter().map(|&b| (1.0 - 2.0 * f64::from(b)) * 4.0).collect();
        assert_eq!(d.decode(rec, &clean).bytes, frame);

        // everything erased: cannot be ok unless it reproduces the frame
        let out = d.decode(rec, &vec![0.0; clean.len()]);
        assert!(!out.ok || out.bytes == frame);

        // inverted polarity: a frame that claims ok must still carry a valid CRC (no panic, no lie)
        let inv: Vec<f64> = clean.iter().map(|v| -v).collect();
        let out = d.decode(rec, &inv);
        assert_eq!(out.ok, crc_ok(&out.bytes));
        assert_ne!(out.bytes, frame);

        // a short erased burst at the head and at the tail is within the code's reach
        for (a, b) in [(0, 8), (clean.len() - 8, clean.len())] {
            let mut x = clean.clone();
            x[a..b].fill(0.0);
            let out = d.decode(rec, &x);
            assert_eq!(out.ok, crc_ok(&out.bytes));
            if out.ok {
                assert_eq!(out.bytes, frame, "{rec}: burst decode returned a different good frame");
            }
        }
    }
}

#[test]
#[should_panic(expected = "disagree on frame length")]
fn truncated_llr_vector_is_refused_loudly() {
    let d = FrameDecoder::new(Bandwidth::Hz500);
    let rec = Bandwidth::Hz500.levels().next().unwrap();
    let (_, n) = shape(&d, rec);
    let _ = d.decode(rec, &vec![1.0; n - 1]);
}

#[test]
fn every_truncation_of_a_valid_header_frame_parses_or_refuses() {
    let h = Header { call: "N0CALL".into(), valid: true, registered: true, comp: 2, reply: 3, offer: 9 };
    for frame_len in [12, 20, 64] {
        let f = h.to_frame(frame_len, 5, 0x42);
        assert!(crc_ok(&f));
        assert_eq!(Header::parse(&f).as_ref(), Some(&h));
        for cut in 0..f.len() {
            let t = &f[..cut];
            let p = Header::parse(t);
            if cut < 11 {
                assert!(p.is_none(), "cut {cut}");
            }
        }
    }
}

#[test]
fn data_frames_roundtrip_through_control_and_terminator_for_every_length() {
    let marker = term_marker(b"N0CALL");
    assert!(marker != 0 && marker != TERMINATOR);
    for frame_len in 4..40usize {
        for last in [None, Some(7u8)] {
            let room = payload_capacity(frame_len, last.is_some());
            for dlen in 0..=room + 1 {
                let data: Vec<u8> = (0..dlen as u8).map(|b| b.wrapping_mul(31) | 0x80).collect();
                let ctrl = Control { reply: 2, compressed: dlen % 2 == 0, hint: (dlen % 8) as u8 };
                let f = build_frame(frame_len, &data, ctrl, last, marker);
                assert!(crc_ok(&f), "len {frame_len} data {dlen}");
                assert!(f.len() >= 3);
                let (c, l, full) = Control::from_byte(f[f.len() - 3]);
                assert_eq!((c, l), (ctrl, last.is_some()));
                assert_eq!(full, dlen >= room);
            }
        }
    }
}
