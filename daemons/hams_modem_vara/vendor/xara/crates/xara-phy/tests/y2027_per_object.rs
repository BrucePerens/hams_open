// SPDX-License-Identifier: AGPL-3.0-or-later
//! The format is chosen per object, not per process: with a second table set loaded (`load_2027_tables`), legacy and
//! 2027 modulators, receivers and codebooks work side by side and do not hear each other. VARA's own 2027 files may
//! not ship, so a named keying (generated here) stands in for them in the 2027 slot; the code path is the same.
mod common;

use common::{Rng, random_frame};
use xara_phy::dat::fm_tables;
use xara_phy::fm::code::Codec;
use xara_phy::fm::level::{FmBandwidth, Record as FmRecord};
use xara_phy::format::Format;
use xara_phy::hf::level::{Bandwidth, Record};
use xara_phy::hf::rx::receiver::{Event, Receiver};
use xara_phy::hf::tx::Modulator;
use xara_phy::keying;

fn decodes(tx: &[f64], fmt: Format, bw: Bandwidth, rec: Record, frame: &[u8], rng: &mut Rng) -> bool {
    let rms = (tx.iter().map(|v| v * v).sum::<f64>() / tx.len() as f64).sqrt();
    let mut x = vec![0.0; 24000];
    x.extend(tx.iter().map(|v| v / (rms + 1e-12) * 0.12));
    x.extend(vec![0.0; 24000]);
    let x: Vec<f64> = x.iter().map(|v| v + 0.002 * rng.gauss()).collect();
    let mut rx = Receiver::new(bw, &[rec], 1, None);
    rx.set_format(fmt);
    assert_eq!(rx.format(), fmt);
    let mut ev: Vec<Event> = x.chunks(480).flat_map(|b| rx.feed(b)).collect();
    ev.extend(rx.flush());
    ev.iter().any(|e| matches!(e, Event::Frame(f) if f.frame.ok && f.frame.bytes == frame))
}

#[test]
fn both_formats_side_by_side_in_one_process() {
    let dir = std::env::temp_dir().join(format!("xara-y2027-per-object-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    keying::write(&dir.join("hf"), "PER-OBJECT", &keying::hf("PER-OBJECT")).unwrap();
    keying::write(&dir.join("fm"), "PER-OBJECT", &keying::fm("PER-OBJECT")).unwrap();
    xara_phy::hf::load_2027_tables(&dir.join("hf")).unwrap();
    xara_phy::fm::code::load_2027_tables(&dir.join("fm")).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    // loading does not switch the process: objects built without a format stay legacy
    assert!(xara_phy::hf::has_2027_tables() && !xara_phy::hf::uses_2027_tables());
    assert_eq!(xara_phy::hf::default_format(), Format::Legacy);
    assert_eq!(xara_phy::fm::code::default_format(), Format::Legacy);

    // HF: one FSK, one PSK and one OFDM level, each sent in each format and received in each format
    let mut rng = Rng::new(2027);
    let bw = Bandwidth::Hz2300;
    let mut got = Vec::new();
    for rec in [1, 4, 8].map(|r| Record::new(r).unwrap()) {
        let frame = random_frame(&mut rng, bw.level(rec).frame_bytes() as usize);
        for sent in Format::ALL {
            let tx = Modulator::with_format(bw, sent).transmission(rec, &[&frame], &mut |n| rng.below(n));
            for heard in Format::ALL {
                got.push((rec.get(), sent, heard, decodes(&tx, heard, bw, rec, &frame, &mut rng)));
            }
        }
    }
    for (rec, sent, heard, ok) in got {
        assert_eq!(ok, sent == heard, "L{rec}: sent {sent:?}, received as {heard:?}");
    }

    // FM: codecs of both formats in one process read different tables
    for fbw in [FmBandwidth::Narrow, FmBandwidth::Wide] {
        let legacy = Codec::with_format(fbw, Format::Legacy);
        let new = Codec::with_format(fbw, Format::Y2027);
        assert_eq!(legacy.tables(FmRecord::Connect).chan, fm_tables(fbw)[FmRecord::Connect.index()].chan);
        assert_ne!(new.tables(FmRecord::Connect).chan, legacy.tables(FmRecord::Connect).chan);
        let frame = vec![0x5a; fbw.level(FmRecord::Connect).layout.k as usize / 8];
        assert_ne!(new.encode(FmRecord::Connect, &frame), legacy.encode(FmRecord::Connect, &frame));
    }
}
