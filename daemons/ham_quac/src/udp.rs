//! The UDP binding: the only part of the crate that opens or uses a socket. Everything sent is readable by anyone who hears it.

use crate::peer::{Identity, Server};
use crate::recovery::Addr;
use crate::trust::Trust;
use std::collections::hash_map::{DefaultHasher, HashMap};
use std::hash::{Hash, Hasher};
use std::net::{SocketAddr, UdpSocket};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Seconds since 1970.
pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn read(path: &str) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("{path}: {e}"))
}

// [@ANCHOR: quac_udp_identity]
/// A station's identity and the authorities it trusts, from PEM files: its certificate chain, its P-256 key, the pinned
/// authorities and, when there is one, a revocation list.
pub fn identity(
    cert: &str,
    key: &str,
    ca: &str,
    crl: Option<&str>,
) -> Result<(Identity, Trust), String> {
    let ssl = |e: openssl::error::ErrorStack| e.to_string();
    let mut trust = Trust::new(&read(ca)?, b"")?;
    if let Some(crl) = crl {
        if !trust.add_crl_pem(&read(crl)?) {
            return Err("the revocation list is not signed by these authorities".into());
        }
    }
    let chain = openssl::x509::X509::stack_from_pem(&read(cert)?)
        .map_err(ssl)?
        .iter()
        .map(|c| c.to_der())
        .collect::<Result<Vec<_>, _>>()
        .map_err(ssl)?;
    let scalar = openssl::pkey::PKey::private_key_from_pem(&read(key)?)
        .and_then(|k| k.ec_key())
        .and_then(|k| k.private_key().to_vec_padded(32))
        .map_err(ssl)?;
    let key = p256::ecdsa::SigningKey::from_slice(&scalar).map_err(|_| "not a P-256 key")?;
    let callsign = trust
        .verify(&chain, unix_now())
        .map_err(|e| format!("your certificate: {e:?}"))?
        .callsign;
    Ok((
        Identity {
            callsign,
            chain,
            key,
        },
        trust,
    ))
}

// [@ANCHOR: quac_udp_id_of]
/// The library's name for a socket address.
pub fn id_of(a: SocketAddr) -> Addr {
    let mut h = DefaultHasher::new();
    a.hash(&mut h);
    h.finish()
}

// [@ANCHOR: quac_udp_receive]
/// One datagram, or none when `wait_ms` passes.
pub fn receive(socket: &UdpSocket, wait_ms: u64) -> Option<(SocketAddr, Vec<u8>)> {
    let wait = Duration::from_millis(wait_ms.max(1));
    if socket.set_read_timeout(Some(wait)).is_err() {
        return None;
    }
    let mut buf = [0u8; 2048];
    socket
        .recv_from(&mut buf)
        .ok()
        .map(|(n, from)| (from, buf[..n].to_vec()))
}

// [@ANCHOR: quac_udp_transmit]
/// Send `packets`.
pub fn transmit(socket: &UdpSocket, to: SocketAddr, packets: &[Vec<u8>]) {
    for p in packets {
        // a packet that does not leave is a lost packet, which the protocol recovers
        if let Err(e) = socket.send_to(p, to) {
            eprintln!("quac: send: {e}");
        }
    }
}

// [@ANCHOR: quac_udp_serve]
/// Run `server` on `socket`: one thread, one socket, every connection, woken by a datagram or the next timer. It does not return.
pub fn serve(server: &mut Server, socket: &UdpSocket) -> ! {
    let started = Instant::now();
    let now_ms = move || u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    // only addresses that were answered are remembered
    let mut addresses: HashMap<Addr, SocketAddr> = HashMap::new();
    loop {
        let wait = server
            .deadline()
            .map_or(1000, |d| d.saturating_sub(now_ms()).clamp(200, 1000));
        match receive(socket, wait) {
            Some((from, packet)) => {
                server.carrier();
                let (to, out) = server.handle_routed(id_of(from), &packet, unix_now());
                if !out.is_empty() {
                    if to == id_of(from) {
                        addresses.insert(to, from);
                    }
                    if let Some(a) = addresses.get(&to) {
                        transmit(socket, *a, &out);
                    }
                }
            }
            None => {
                for (to, out) in server.poll(now_ms()) {
                    if let Some(a) = addresses.get(&to) {
                        transmit(socket, *a, &out);
                    }
                }
            }
        }
    }
}
