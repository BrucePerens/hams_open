// SPDX-License-Identifier: AGPL-3.0-or-later
//! The oracle's golden FST4/FST4W vectors (tests/fst4_data/oracle_golden.txt, made by tools/fst4_oracle/fst4_vectors) for the FST4 tests.

pub struct Golden {
    /// The message as WSJT-X sends it.
    pub msg: String,
    /// False for FST4, true for FST4W.
    pub wspr: bool,
    /// Information bits: 101 (77 scrambled message + CRC-24) or 74 (50 + CRC-24).
    pub info: Vec<u8>,
    /// The 240-bit code word.
    pub cw: Vec<u8>,
    /// The 160 channel tones.
    pub tones: Vec<u8>,
}

pub fn golden() -> Vec<Golden> {
    include_str!("../fst4_data/oracle_golden.txt")
        .lines()
        .map(|l| {
            let f: Vec<&str> = l.split('|').collect();
            let digits = |s: &str| s.bytes().map(|c| c - b'0').collect::<Vec<u8>>();
            Golden {
                msg: f[0].trim().into(),
                wspr: f[1] == "1",
                info: digits(f[2]),
                cw: digits(f[3]),
                tones: digits(f[4]),
            }
        })
        .collect()
}
