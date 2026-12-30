// SPDX-License-Identifier: AGPL-3.0-or-later
//! Our DMR data block coding against MMDVMHost's (test oracle only, run as a separate program:
//! tools/dmr_host_oracle). Without DMR_HOST_ORACLE_DIR the test prints a notice and passes.
use ham_digital_modes::dmr_fec::bptc_196_96_decode;
use ham_digital_modes::dmr_short_lc::{dmr_short_lc_crc, dmr_short_lc_encode, DmrShortLc};
use ham_digital_modes::dmr_trellis::{dmr_trellis34_decode, dmr_trellis34_encode};
use std::io::Write;
use std::process::{Command, Stdio};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
// Tests [@ANCHOR: ham_digital_modes:dmr_trellis34_encode]
// Tests [@ANCHOR: ham_digital_modes:dmr_trellis34_decode]
fn data_blocks_match_mmdvmhost() {
    let Ok(dir) = std::env::var("DMR_HOST_ORACLE_DIR") else {
        eprintln!("DMR_HOST_ORACLE_DIR not set (tools/dmr_host_oracle/build.sh), test skipped");
        return;
    };
    let mut seed = 1u32;
    let blocks: Vec<[u8; 18]> = (0..300)
        .map(|_| {
            std::array::from_fn(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 24) as u8
            })
        })
        .collect();
    let script: String = blocks
        .iter()
        .map(|b| format!("3 {}\n1 {}\n", hex(b), hex(&b[..12])))
        .collect();
    let mut child = Command::new(format!("{dir}/mmdvmhost_dmr"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("run the oracle");
    let mut stdin = child.stdin.take().unwrap();
    let writer = std::thread::spawn(move || stdin.write_all(script.as_bytes()));
    let out = child.wait_with_output().unwrap();
    writer.join().unwrap().unwrap();
    let out = String::from_utf8(out.stdout).unwrap();
    let theirs: Vec<Vec<u8>> = out
        .lines()
        .map(|l| {
            (0..l.len() / 2)
                .map(|i| u8::from_str_radix(&l[2 * i..2 * i + 2], 16).unwrap())
                .collect()
        })
        .collect();
    assert_eq!(theirs.len(), 2 * blocks.len());
    for (block, pair) in blocks.iter().zip(theirs.chunks(2)) {
        let info: [u8; 196] = std::array::from_fn(|n| {
            let i = if n < 98 { n } else { n + 68 };
            pair[0][i / 8] >> (7 - i % 8) & 1
        });
        assert_eq!(info, dmr_trellis34_encode(block));
        assert_eq!(dmr_trellis34_decode(&info), Ok((*block, 0)));
        let mut raw = [0u8; 25];
        for n in 0..196 {
            let i = if n < 98 { n } else { n + 68 };
            raw[n / 8] |= (pair[1][i / 8] >> (7 - i % 8) & 1) << (7 - n % 8);
        }
        assert_eq!(bptc_196_96_decode(&raw).unwrap(), block[..12]);
    }
}

#[test]
// Tests [@ANCHOR: ham_digital_modes:dmr_short_lc_encode]
// Tests [@ANCHOR: ham_digital_modes:dmr_short_lc_crc]
fn short_lc_matches_mmdvmhost() {
    let Ok(dir) = std::env::var("DMR_HOST_ORACLE_DIR") else {
        eprintln!("DMR_HOST_ORACLE_DIR not set (tools/dmr_host_oracle/build.sh), test skipped");
        return;
    };
    let all: Vec<DmrShortLc> = (0..=255u8)
        .map(|n| DmrShortLc {
            opcode: n % 16,
            data: [n, n.wrapping_mul(7), 255 - n],
        })
        .collect();
    let script: String = all
        .iter()
        .map(|lc| {
            let mut bytes = vec![lc.opcode];
            bytes.extend(lc.data);
            bytes.push(dmr_short_lc_crc(&bytes));
            format!("S {}\n", hex(&bytes))
        })
        .collect();
    let mut child = Command::new(format!("{dir}/mmdvmhost_dmr"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("run the oracle");
    let mut stdin = child.stdin.take().unwrap();
    let writer = std::thread::spawn(move || stdin.write_all(script.as_bytes()));
    let out = child.wait_with_output().unwrap();
    writer.join().unwrap().unwrap();
    let out = String::from_utf8(out.stdout).unwrap();
    assert_eq!(out.lines().count(), all.len());
    for (lc, line) in all.iter().zip(out.lines()) {
        let theirs: [u8; 68] = std::array::from_fn(|n| {
            u8::from_str_radix(&line[n / 8 * 2..n / 8 * 2 + 2], 16).unwrap() >> (7 - n % 8) & 1
        });
        assert_eq!(theirs, dmr_short_lc_encode(lc), "{lc:?}");
    }
}
