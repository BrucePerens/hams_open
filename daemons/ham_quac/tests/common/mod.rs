//! A client K1ABC and a server W1XYZ under one test authority, with certificates of 620 bytes like the member certificate of HAM-0029
//! section 4.1.
#![allow(dead_code, clippy::expect_used)]
use ham_quac::peer::{Client, Identity, Server};
pub mod testkit;
use std::cell::RefCell;
use std::rc::Rc;
use testkit::Pki;

pub const NOW: u64 = 1_800_000_000;
pub const YEAR: u64 = 365 * 86400;
pub const SERVER_NAME: &str = "w1xyz.ham";
pub const GET: &[u8] = b"GET /index HTTP/1.1\r\n\r\n";
pub const POST: &[u8] = b"POST /log HTTP/1.1\r\n\r\nqso";

/// Every request the server acted on.
pub type Acted = Rc<RefCell<Vec<Vec<u8>>>>;

pub struct World {
    pub pki: Pki,
    pub client: Client,
    pub server: Server,
    pub acted: Acted,
    pub cid: Identity,
    pub sid: Identity,
}

/// A server of `sid` with an empty cache that started a day before `NOW`, logging into `acted`.
pub fn server_of(pki: &Pki, sid: &Identity, acted: &Acted) -> Server {
    let log = acted.clone();
    let mut s = Server::new(
        sid.clone(),
        pki.trust(),
        &[SERVER_NAME],
        NOW - 86400,
        move |req| {
            log.borrow_mut().push(req.to_vec());
            b"200 ok".to_vec()
        },
    );
    // the tests of the opening and of the certificate cache run without tickets; resumption tests turn them on
    s.ticket_minutes = 0;
    s
}

/// Certificates valid from a year before `NOW` to a year after; a server that started a day before `NOW`.
pub fn world() -> World {
    world_with(NOW - YEAR, NOW + YEAR, NOW + YEAR)
}

/// The client's and the server's certificates valid to `client_to` and `server_to`.
pub fn world_with(from: u64, client_to: u64, server_to: u64) -> World {
    let pki = Pki::new();
    let cid = pki.issue("K1ABC", 100, from, client_to, Some(620));
    let sid = pki.issue("W1XYZ", 200, from, server_to, Some(620));
    let acted: Acted = Rc::default();
    let server = server_of(&pki, &sid, &acted);
    let client = Client::new(cid.clone(), pki.trust());
    World {
        pki,
        client,
        server,
        acted,
        cid,
        sid,
    }
}
