// SPDX-License-Identifier: AGPL-3.0-or-later
//! A hub request decoded from the wire is rendered into `hostapd.conf` and `dnsmasq.conf` text: no panic, and a value must not add a line.
//! Whatever the free text is, an accepted request produces only printable ASCII and the same number of lines as the same request with
//! plain text in the free-text fields.
#![no_main]
use libfuzzer_sys::fuzz_target;
use relay_broker::hub::{bridged_hostapd_conf, dnsmasq_conf, hostapd_conf, takeover_dnsmasq_conf};
use relay_broker::wire::Request;

fn clean(text: &str) {
    assert!(text
        .bytes()
        .all(|b| b == b'\n' || (0x20..0x7F).contains(&b)));
}

fuzz_target!(|data: &[u8]| {
    match Request::decode(data) {
        Ok(Request::HubStart(s)) => {
            let mut plain = s.clone();
            plain.ssid = "ssid".into();
            plain.passphrase = "passphrase".into();
            plain.interface = "wlan0".into();
            plain.relay_name = "relay".into();
            for (got, base) in [
                (hostapd_conf(&s), hostapd_conf(&plain)),
                (dnsmasq_conf(&s), dnsmasq_conf(&plain)),
            ] {
                if let (Ok(g), Ok(b)) = (got, base) {
                    clean(&g);
                    assert_eq!(g.lines().count(), b.lines().count());
                }
            }
        }
        Ok(Request::BridgedApStart(s)) => {
            let mut plain = s.clone();
            plain.ssid = "ssid".into();
            plain.passphrase = "passphrase".into();
            plain.interface = "wlan0".into();
            plain.bridge = "br0".into();
            if let (Ok(g), Ok(b)) = (bridged_hostapd_conf(&s), bridged_hostapd_conf(&plain)) {
                clean(&g);
                assert_eq!(g.lines().count(), b.lines().count());
            }
        }
        Ok(Request::HubTakeoverStart(s)) => {
            let mut plain = s.clone();
            plain.interface = "br0".into();
            plain.relay_name = "relay".into();
            if let (Ok(g), Ok(b)) = (takeover_dnsmasq_conf(&s), takeover_dnsmasq_conf(&plain)) {
                clean(&g);
                assert_eq!(g.lines().count(), b.lines().count());
            }
        }
        _ => {}
    }
});
