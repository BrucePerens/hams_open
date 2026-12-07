//! A CQ frame with a valid CRC can carry any 48 bits. The host line built from it must be a line a client can parse.
use xara_arq::cq;

fn payload(symbols: [u64; 7], tail: u64) -> Vec<u8> {
    let v = symbols.iter().fold(0u64, |a, &s| a << 6 | s) << 6 | tail;
    v.to_be_bytes()[2..].to_vec()
}

#[test]
fn cq_with_a_space_inside_the_call_is_refused() {
    // "N0" ' ' "CALL": symbols N=14 0=27 ' '=0 C=3 A=1 L=12 L=12
    let p = payload([14, 27, 0, 3, 1, 12, 12], 2 * 16);
    assert_eq!(cq::parse(&p), None, "{:?}", cq::parse(&p).map(|c| c.host_line()));
}

#[test]
fn cq_with_an_unassigned_symbol_is_refused() {
    // 63 is outside the 37-symbol call alphabet; it must not vanish and leave a different, valid-looking call.
    let p = payload([14, 27, 63, 3, 1, 12, 12], 2 * 16);
    assert_eq!(cq::parse(&p), None, "{:?}", cq::parse(&p).map(|c| c.host_line()));
}

#[test]
fn cq_with_an_empty_call_is_refused() {
    let p = payload([0; 7], 2 * 16);
    assert_eq!(cq::parse(&p), None, "{:?}", cq::parse(&p).map(|c| c.host_line()));
}
