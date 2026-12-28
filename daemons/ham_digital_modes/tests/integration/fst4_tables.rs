// SPDX-License-Identifier: AGPL-3.0-or-later
//! The LDPC(240,101) and LDPC(240,74) tables of FST4 and FST4W (src/fst4/tables.rs) are internally consistent and agree with
//! the code words WSJT-X's own encoder makes (the oracle, see tools/fst4_oracle).
use super::fst4_golden::golden;
use ham_digital_modes::fst4::tables::*;

/// For each check, the 0-based bits it covers.
fn checks(nm: &[&[u8]], nrw: &[u8]) -> Vec<Vec<usize>> {
    nm.iter()
        .zip(nrw)
        .map(|(row, &n)| row[..n as usize].iter().map(|&b| b as usize - 1).collect())
        .collect()
}

fn consistent(mn: &[[u8; 3]], nm: &[&[u8]], nrw: &[u8], m: usize) {
    assert_eq!(mn.len(), 240);
    assert_eq!(nm.len(), m);
    // Row lengths match the stated counts and the padding is zero.
    for (row, &n) in nm.iter().zip(nrw) {
        assert!(row[..n as usize].iter().all(|&b| (1..=240).contains(&b)));
        assert!(row[n as usize..].iter().all(|&b| b == 0));
    }
    // Every bit sits in three distinct checks, and MN and NM describe the same graph.
    let chk = checks(nm, nrw);
    for (j, c3) in mn.iter().enumerate() {
        assert!(
            c3[0] != c3[1] && c3[1] != c3[2] && c3[0] != c3[2],
            "bit {j}"
        );
        for &c in c3 {
            assert!(chk[c as usize - 1].contains(&j), "bit {j} not in check {c}");
        }
    }
    let edges: usize = chk.iter().map(Vec::len).sum();
    assert_eq!(edges, 3 * 240);
}

#[test]
fn parity_graphs_are_consistent() {
    let nm101: Vec<&[u8]> = NM_101.iter().map(|r| &r[..]).collect();
    consistent(&MN_101, &nm101, &NRW_101, 139);
    let nm74: Vec<&[u8]> = NM_74.iter().map(|r| &r[..]).collect();
    consistent(&MN_74, &nm74, &NRW_74, 166);
    assert_eq!(GENERATOR_101.len(), 139);
    assert!(GENERATOR_101.iter().all(|g| g.len() == 26));
    assert_eq!(GENERATOR_74.len(), 166);
    assert!(GENERATOR_74.iter().all(|g| g.len() == 19));
}

#[test]
fn oracle_code_words_satisfy_every_check() {
    let g = golden();
    assert!(g.iter().any(|e| e.wspr) && g.iter().any(|e| !e.wspr));
    for e in &g {
        assert_eq!(e.cw.len(), 240);
        let (nm, nrw): (Vec<&[u8]>, &[u8]) = if e.wspr {
            (NM_74.iter().map(|r| &r[..]).collect(), &NRW_74)
        } else {
            (NM_101.iter().map(|r| &r[..]).collect(), &NRW_101)
        };
        for (i, c) in checks(&nm, nrw).iter().enumerate() {
            let parity: u8 = c.iter().map(|&j| e.cw[j]).sum::<u8>() & 1;
            assert_eq!(parity, 0, "{}: check {i}", e.msg);
        }
        // Systematic: the information bits come first.
        assert_eq!(&e.cw[..e.info.len()], &e.info[..], "{}", e.msg);
    }
}

#[test]
fn oracle_frames_have_the_sync_words_and_gray_coded_data() {
    const S1: [u8; 8] = [0, 1, 3, 2, 1, 0, 2, 3];
    const S2: [u8; 8] = [2, 3, 1, 0, 3, 2, 0, 1];
    for e in &golden() {
        assert_eq!(e.tones.len(), 160);
        for (start, word) in [(0, S1), (38, S2), (76, S1), (114, S2), (152, S1)] {
            assert_eq!(&e.tones[start..start + 8], &word, "{}", e.msg);
        }
        let data: Vec<u8> = (8..160)
            .filter(|i| !matches!(i, 38..=45 | 76..=83 | 114..=121 | 152..=159))
            .map(|i| e.tones[i])
            .collect();
        assert_eq!(data.len(), 120);
        for (i, &t) in data.iter().enumerate() {
            let bits = (e.cw[2 * i] << 1) | e.cw[2 * i + 1];
            let gray = [0u8, 1, 3, 2][bits as usize];
            assert_eq!(t, gray, "{} data symbol {i}", e.msg);
        }
    }
}
