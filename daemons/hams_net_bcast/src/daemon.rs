//! The UDP transport of a Hamlink router: one socket, a fixed list of neighbours, the hello timer and the dead-neighbour rule. A frame
//! counts only from a configured neighbour's address and only when its first field names that neighbour's callsign (HAM-0013). The
//! certificate lookups are the caller's closures, so the certificate store can be a file directory or a test.

use crate::flood::{decode_frame, encode_frame, Out, Peer, Wire};
use crate::lsdb::{Installer, MemberKey};
use crate::router::{Router, RF_DEAD_SECS};
use crate::{Message, Signer};
use std::io;
use std::net::{SocketAddr, UdpSocket};

/// Seconds between hellos.
pub const HELLO_SECS: u64 = 60;

/// Turns a message's certificate fingerprint into its signer (chain, CRL and callsign are checked by the caller).
pub type Resolve = Box<dyn Fn(&Message) -> Option<Signer>>;
/// Turns a member certificate fingerprint (hex) into its key and `notBefore`.
pub type Keys = Box<dyn Fn(&str) -> Option<MemberKey>>;

// [@ANCHOR: hams_net_daemon_neighbour]
/// A configured neighbour: its callsign and the UDP address its frames come from and go to.
#[derive(Clone, Debug)]
pub struct Neighbour {
    /// Callsign, named at the start of every frame it sends.
    pub call: String,
    /// UDP address.
    pub addr: SocketAddr,
}

// [@ANCHOR: hams_net_daemon]
/// The router, its socket and its neighbours. Drive it with [`Daemon::step`].
pub struct Daemon<I: Installer> {
    router: Router<I>,
    me: String,
    sock: UdpSocket,
    nbrs: Vec<Neighbour>,
    up: Vec<bool>,
    heard: Vec<u64>,
    resolve: Resolve,
    keys: Keys,
    last_tick: u64,
}

impl<I: Installer> Daemon<I> {
    // [@ANCHOR: hams_net_daemon_new]
    /// Use the bound socket, number the neighbours by position, and greet them all.
    pub fn new(
        me: &str,
        sock: UdpSocket,
        nbrs: Vec<Neighbour>,
        router: Router<I>,
        resolve: Resolve,
        keys: Keys,
        now: u64,
    ) -> io::Result<Self> {
        sock.set_nonblocking(true)?;
        let n = nbrs.len();
        let mut d = Daemon {
            router,
            me: me.to_string(),
            sock,
            nbrs,
            up: vec![false; n],
            heard: vec![now; n],
            resolve,
            keys,
            last_tick: now,
        };
        for p in 0..n {
            d.bring_up(p, now);
        }
        Ok(d)
    }

    /// The router, for the caller's own publishing and its tables.
    pub fn router(&mut self) -> &mut Router<I> {
        &mut self.router
    }

    /// The UDP address the socket is bound to.
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.sock.local_addr()
    }

    // [@ANCHOR: hams_net_daemon_bring_up]
    /// A neighbour is heard (again): greet it.
    fn bring_up(&mut self, p: usize, now: u64) {
        self.heard[p] = now;
        if !self.up[p] {
            self.up[p] = true;
            self.router.set_neighbour_down(&self.nbrs[p].call, false);
            let outs = self.router.add_peer(p as Peer);
            self.send(outs);
        }
    }

    // [@ANCHOR: hams_net_daemon_send]
    /// Frames to their neighbours; a send error drops the frame (the next hello and the pending-fetch retry cover it).
    fn send(&self, outs: Vec<Out>) {
        for o in outs {
            if let Some(n) = self.nbrs.get(o.to as usize) {
                let _ = self.sock.send_to(&encode_frame(&self.me, &o.wire), n.addr);
            }
        }
    }

    // [@ANCHOR: hams_net_daemon_step]
    /// Take every waiting datagram, then run the hello tick when it is due: neighbours silent for [`RF_DEAD_SECS`] are taken down,
    /// the flood node and the database refresh. `now` is monotonic seconds. Never blocks.
    pub fn step(&mut self, now: u64) -> io::Result<()> {
        let mut buf = [0u8; 2048];
        loop {
            let (len, from) = match self.sock.recv_from(&mut buf) {
                Ok(v) => v,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => return Err(e),
            };
            let Some(p) = self.nbrs.iter().position(|n| n.addr == from) else {
                continue;
            };
            let Some((station, wire)) = decode_frame(&buf[..len]) else {
                continue;
            };
            if station != self.nbrs[p].call {
                continue;
            }
            self.bring_up(p, now);
            let outs = self
                .router
                .handle(p as Peer, wire, &*self.resolve, &*self.keys, now);
            self.send(outs);
        }
        if now.saturating_sub(self.last_tick) >= HELLO_SECS {
            self.last_tick = now;
            for p in 0..self.nbrs.len() {
                if self.up[p] && now.saturating_sub(self.heard[p]) >= RF_DEAD_SECS {
                    self.up[p] = false;
                    self.router.remove_peer(p as Peer);
                    self.router.set_neighbour_down(&self.nbrs[p].call, true);
                }
            }
            let outs = self.router.tick(&*self.keys, now);
            self.send(outs);
            // a neighbour taken down still hears us, so the first frame back brings it up again
            let hello = Wire::Hello {
                root: self.router.node().root(),
            };
            let down: Vec<Out> = (0..self.nbrs.len())
                .filter(|p| !self.up[*p])
                .map(|p| Out {
                    to: p as Peer,
                    wire: hello.clone(),
                })
                .collect();
            self.send(down);
        }
        Ok(())
    }
}
