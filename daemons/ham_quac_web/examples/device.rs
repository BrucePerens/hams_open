//! An antenna rotator with a web page: anyone may read the heading, only the station's own callsign may turn it.
//! `device NAME CERT KEY CA [ADDR]`

use ham_quac::udp;
use ham_quac_web::{Response, Site};
use std::cell::Cell;
use std::net::UdpSocket;
use std::rc::Rc;

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [name, cert, key, ca, rest @ ..] = args.as_slice() else {
        return Err("usage: device NAME CERT KEY CA [ADDR]".into());
    };
    let (identity, trust) = udp::identity(cert, key, ca, None)?;
    let listen = rest.first().map_or("127.0.0.1:8443", String::as_str);
    let socket = UdpSocket::bind(listen).map_err(|e| format!("{listen}: {e}"))?;
    let owner = identity.callsign.clone();
    let heading = Rc::new(Cell::new(0u16));
    let shown = heading.clone();
    Site::new()
        .get("/", move |_| {
            Response::html(format!("<p>Heading {} degrees</p>", shown.get()))
        })
        .post("/heading", move |r| {
            if r.caller != owner {
                return Response::status(403);
            }
            match std::str::from_utf8(r.body)
                .ok()
                .and_then(|b| b.parse().ok())
            {
                Some(degrees) if degrees < 360 => {
                    heading.set(degrees);
                    Response::status(200)
                }
                _ => Response::status(400),
            }
        })
        .serve(identity, trust, name, &socket)
}
