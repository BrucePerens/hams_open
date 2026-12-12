//! `hams_net_probe serve UDP_PORT TCP_PORT` on one host, `hams_net_probe check PEER_IP UDP_PORT TCP_PORT` on a host behind
//! another AREDN node. Prints `udp ok` / `http ok` or the failing leg; exit 0 only when both pass.

use hams_net_bcast::probe::*;
use std::net::{IpAddr, SocketAddr, TcpListener, UdpSocket};
use std::time::Duration;

fn usage() -> ! {
    eprintln!("usage: hams_net_probe serve UDP_PORT TCP_PORT | check PEER_IP UDP_PORT TCP_PORT");
    std::process::exit(2)
}

// [@ANCHOR: hams_net_probe_main]
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let port = |s: &str| s.parse::<u16>().unwrap_or_else(|_| usage());
    match a.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["serve", u, t] => {
            let (u, t) = (port(u), port(t));
            let udp = UdpSocket::bind(("::", u)).or_else(|_| UdpSocket::bind(("0.0.0.0", u)));
            let tcp = TcpListener::bind(("::", t)).or_else(|_| TcpListener::bind(("0.0.0.0", t)));
            let (Ok(udp), Ok(tcp)) = (udp, tcp) else {
                eprintln!("cannot bind the ports");
                std::process::exit(1)
            };
            std::thread::spawn(move || serve_udp(&udp, None));
            let _ = serve_http(&tcp, None);
        }
        ["check", ip, u, t] => {
            let Ok(ip) = ip.parse::<IpAddr>() else {
                usage()
            };
            let wait = Duration::from_secs(5);
            let mut bad = false;
            for (name, r) in [
                ("udp", check_udp(SocketAddr::new(ip, port(u)), wait)),
                ("http", check_http(SocketAddr::new(ip, port(t)), wait)),
            ] {
                match r {
                    Ok(()) => println!("{name} ok"),
                    Err(e) => {
                        println!("{name} FAIL: {e}");
                        bad = true;
                    }
                }
            }
            std::process::exit(i32::from(bad));
        }
        _ => usage(),
    }
}
