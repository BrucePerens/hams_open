// SPDX-License-Identifier: AGPL-3.0-or-later
//! Certificates and CRLs from the network or the package files. The input is cut at lines `#SEP` into: pinned roots (PEM), CRLs (PEM),
//! intermediates (PEM), a broadcast message whose chain is the signer chain, a member chain (one DER per remaining part), the router
//! and hub certificates. Nothing panics in `CertStore::new`, `signer`, `member_key` (in-band chain, wrong fingerprint, remembered
//! certificate), `cert_callsign` and `accept_hub_router`.
#![no_main]
use hams_net_bcast::certs::{CertStore, HubAdmission};
use hams_net_bcast::routing::{Grants, HubList, Prefix};
use hams_net_bcast::{decode, sha256};
use libfuzzer_sys::fuzz_target;
use std::net::{IpAddr, Ipv6Addr};

fn parts(data: &[u8]) -> Vec<&[u8]> {
    let sep = b"\n#SEP\n";
    let mut v = Vec::new();
    let mut from = 0;
    let mut i = 0;
    while i + sep.len() <= data.len() {
        if &data[i..i + sep.len()] == sep {
            v.push(&data[from..i]);
            i += sep.len();
            from = i;
        } else {
            i += 1;
        }
    }
    v.push(&data[from..]);
    v
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fuzz_target!(|data: &[u8]| {
    let p = parts(data);
    let get = |i: usize| -> &[u8] { p.get(i).copied().unwrap_or(&[]) };
    let key = [4u8; 65];
    let Ok(store) = CertStore::new(get(0), get(1), get(2), &[key]) else {
        return;
    };
    if let Some(m) = decode(get(3)) {
        let _ = store.signer(&m);
        let _ = store.signer(&m);
    }
    let chain: Vec<Vec<u8>> = p.iter().skip(4).map(|c| c.to_vec()).collect();
    if let Some(leaf) = chain.first() {
        let _ = store.cert_callsign(leaf);
        let _ = store.member_key(&hex(&sha256(leaf)), &chain);
        let _ = store.member_key(&hex(&sha256(leaf)), &[]);
        let _ = store.member_key(&hex(&[0u8; 32]), &chain);
    }
    let _ = store.member_key("zz", &chain);
    let list = HubList::default();
    let grants = Grants::default();
    let revoked = get(1);
    let a = HubAdmission {
        attached_hub: "W1AW",
        list: &list,
        grants: &grants,
        member: Prefix {
            addr: IpAddr::V6(Ipv6Addr::UNSPECIFIED),
            len: 60,
        },
        hub_revoked: Some(revoked),
        messages: &[],
        now: Some(1_700_000_000),
    };
    let _ = store.accept_hub_router(get(4), get(5), &a);
});
