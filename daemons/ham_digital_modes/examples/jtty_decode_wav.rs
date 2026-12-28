// SPDX-License-Identifier: AGPL-3.0-or-later
//! Decode JTTY messages in 12 kHz mono 16-bit wav files: `jtty_decode_wav file.wav [...]`.
use ham_digital_modes::jtty::decode::{decode, decode_frames};

fn main() {
    for path in std::env::args().skip(1) {
        let d = std::fs::read(&path).expect("read wav");
        let x: Vec<f32> = d[44..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| i16::from_le_bytes(*c) as f32)
            .collect();
        if std::env::var("JTTY_FRAMES").is_ok() {
            for f in decode_frames(&x, 200.0, 2800.0) {
                println!(
                    "frame {:7.3}s {:7.1} Hz sync {:.2} eom {} {}",
                    f.start,
                    f.freq,
                    f.sync,
                    f.eom,
                    f.atom.render()
                );
            }
        }
        for m in decode(&x, 200.0, 2800.0) {
            println!(
                "{path} {:7.2}s {:7.1} Hz {} frames{}  {}",
                m.start,
                m.freq,
                m.frames,
                if m.complete { "" } else { " (open)" },
                m.text
            );
        }
    }
}
