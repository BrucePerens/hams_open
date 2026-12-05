//! A connect request that asks for VARA's AES link must not be answered as an unencrypted link: the peer would send
//! ciphertext and the client would receive it as data, under an UNENCRYPTED LINK notice.
use xara_arq::fm::{Config, Output, Session, State};
use xara_arq::host::HostEvent;
use xara_phy::fm::frame::Record0;
use xara_phy::fm::level::FmBandwidth;

fn connect_request(aes: bool) -> Vec<u8> {
    let mut r = Record0::connect("N0CALL", "N1CALL", "", "", true, false);
    r.aes = aes;
    r.to_bytes().unwrap()
}

fn answer(aes: bool) -> (State, Vec<HostEvent>) {
    let mut s = Session::new(Config::new(FmBandwidth::Narrow, "N1CALL"));
    s.on_record0(1000, &connect_request(aes), 20.0);
    let mut host = Vec::new();
    while let Some(o) = s.pop() {
        if let Output::Host(h) = o {
            host.push(h);
        }
    }
    (s.state(), host)
}

#[test]
fn a_plain_connect_request_is_answered() {
    let (state, host) = answer(false);
    assert_ne!(state, State::Listen);
    assert!(host.iter().any(|h| matches!(h, HostEvent::Connected { .. })), "{host:?}");
}

#[test]
fn an_aes_connect_request_is_not_answered_as_unencrypted() {
    let (state, host) = answer(true);
    assert_eq!(state, State::Listen, "{host:?}");
    assert!(!host.iter().any(|h| matches!(h, HostEvent::Connected { .. } | HostEvent::Unencrypted)), "{host:?}");
}
