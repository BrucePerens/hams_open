//! The UDP transport of a Hamlink router: one socket, a fixed list of neighbours, the hello timer and the dead-neighbour rule. A frame
//! counts only from a configured neighbour's address and only when its first field names that neighbour's callsign (HAM-0013). The
//! certificate lookups are the caller's closures, so the certificate store can be a file directory or a test.

use crate::flood::{decode_frame, encode_frame, Out, Peer, Wire, LOCAL};
use crate::lsdb::{Installer, KeyFn};
use crate::router::{Liveness, Router, RF_DEAD_SECS};
use crate::routing::LinkKind;
use crate::{sha256, ChannelId, Message, Signer};
use std::io;
use std::net::{SocketAddr, UdpSocket};

/// Seconds between hellos.
pub const HELLO_SECS: u64 = 60;

// [@ANCHOR: hams_net_struct_resolve]
/// Turns a message's certificate fingerprint into its signer (chain, CRL and callsign are checked by the caller).
pub type Resolve = Box<dyn Fn(&Message) -> Option<Signer>>;
// [@ANCHOR: hams_net_struct_keys]
/// Turns a member certificate fingerprint (hex) into its key and `notBefore`.
pub type Keys = Box<KeyFn<'static>>;

// [@ANCHOR: hams_net_daemon_admit]
/// Decides whether a peer's presented chain (its router certificate, then the hub certificate) admits the neighbour of that callsign; the router holds the lists.
pub type Admit<I> = Box<dyn Fn(&Router<I>, &str, &[Vec<u8>]) -> bool>;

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
    /// When a frame from the neighbour last counted (`None`: never).
    frame_at: Vec<Option<u64>>,
    resolve: Resolve,
    keys: Keys,
    last_tick: u64,
    /// Neighbours that must present a certificate before they count, and the rule that admits them.
    gated: Vec<bool>,
    /// Neighbours subject to the admission rule (a gated one is down now; a required one that was admitted is judged again at each Cert frame).
    required: Vec<bool>,
    admit: Option<Admit<I>>,
    /// The chain this router presents to its neighbours (its router certificate, then its hub certificate), if it has one.
    presented: Option<Vec<Vec<u8>>>,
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
            frame_at: vec![None; n],
            resolve,
            keys,
            last_tick: now,
            gated: vec![false; n],
            required: vec![false; n],
            admit: None,
            presented: None,
        };
        for p in 0..n {
            d.bring_up(p, now);
        }
        Ok(d)
    }

    // [@ANCHOR: hams_net_daemon_require_admission]
    /// From now on the neighbours `peers` (by position) count only after a [`Wire::Cert`] frame that `admit` accepts (HAM-0026 section 4);
    /// until then they are down (no route runs over them) and their other frames are ignored; one that goes silent must present again.
    pub fn require_admission(&mut self, peers: &[usize], admit: Admit<I>) {
        for &p in peers {
            if p < self.gated.len() {
                self.gated[p] = true;
                self.required[p] = true;
                if self.up[p] {
                    self.up[p] = false;
                    self.router.remove_peer(p as Peer);
                }
                self.router.set_neighbour_down(&self.nbrs[p].call, true);
            }
        }
        self.admit = Some(admit);
    }

    // [@ANCHOR: hams_net_daemon_present]
    /// The certificates this router presents to its neighbours at every hello.
    pub fn present(&mut self, chain: Vec<Vec<u8>>) {
        let cert = Wire::Cert {
            chain: chain.clone(),
        };
        self.presented = Some(chain);
        let all: Vec<Out> = (0..self.nbrs.len())
            .map(|p| Out {
                to: p as Peer,
                wire: cert.clone(),
            })
            .collect();
        self.send(all);
    }

    // [@ANCHOR: hams_net_daemon_set_rf]
    /// Neighbour `p` (by position) is reached over RF: no `key:` channel is sent to it.
    pub fn set_rf(&mut self, p: usize) {
        self.router.node().set_rf(p as Peer, true);
    }

    /// The router, for the caller's own publishing and its tables.
    pub fn router(&mut self) -> &mut Router<I> {
        &mut self.router
    }

    // [@ANCHOR: hams_net_daemon_inject]
    /// A hub operator's own new message (the head, which presents the signer's chain, and the whole file, as `POST /bcast/<channel>` takes them):
    /// handled as if it came from [`LOCAL`] and flooded to the neighbours that are up. An error says the message was not accepted.
    pub fn inject(&mut self, head: Message, file: Vec<u8>, now: u64) -> Result<(), String> {
        let (channel, seq, file_sha256) = (head.channel, head.seq, head.file_sha256);
        for wire in [
            Wire::Push(head),
            Wire::File {
                channel,
                seq,
                bytes: file,
            },
        ] {
            let outs = self
                .router
                .handle(LOCAL, wire, &*self.resolve, &*self.keys, now);
            self.send(outs);
        }
        match self.router.node().file(&channel) {
            // the held file must be this message's own: the same seq with other content (a replay) is not accepted
            Some((held, bytes)) if held == seq && sha256(bytes) == file_sha256 => Ok(()),
            _ => Err(
                "not accepted: the signer, the channel, the seq or the file hash is wrong".into(),
            ),
        }
    }

    // [@ANCHOR: hams_net_daemon_head]
    /// The last message accepted for `channel`, for the next `seq` of the publisher.
    pub fn head(&mut self, channel: &ChannelId) -> Option<Message> {
        self.router.node().serve_head(channel).cloned()
    }

    // [@ANCHOR: hams_net_daemon_live_links]
    /// The liveness of the neighbours in `links` for the hub's own routing file: one is up while its frames arrive (a frame over a
    /// tunnel also shows its handshake is fresh).
    pub fn live_links(&self, links: &[(String, LinkKind, u32)], now: u64) -> Liveness {
        let mut live = Liveness::default();
        for (call, _, _) in links {
            let at = self
                .nbrs
                .iter()
                .zip(&self.frame_at)
                .find_map(|(n, at)| (n.call == *call).then_some(*at).flatten());
            if let Some(at) = at {
                live.rf_hello(call, at);
                live.tunnel_handshake_age(call, Some(now.saturating_sub(at)));
            }
        }
        live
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
        // a whole datagram: a list file or an RPKI-proven delegation record is larger than one radio frame
        let mut buf = vec![0u8; 65536];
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
            if let Wire::Cert { chain } = &wire {
                if let Some(admit) = &self.admit {
                    // every Cert frame (one per hello) is judged again, so a certificate revoked after the peer was admitted cuts it off
                    let ok = self.required[p] && admit(&self.router, &self.nbrs[p].call, chain);
                    if ok && self.gated[p] {
                        self.gated[p] = false;
                        self.bring_up(p, now);
                    } else if !ok && self.required[p] && !self.gated[p] {
                        self.gated[p] = true;
                        self.up[p] = false;
                        self.frame_at[p] = None;
                        self.router.remove_peer(p as Peer);
                        self.router.set_neighbour_down(&self.nbrs[p].call, true);
                    }
                }
                continue;
            }
            if self.gated[p] {
                continue;
            }
            self.bring_up(p, now);
            self.frame_at[p] = Some(now);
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
                    // a neighbour that comes back is judged again: its certificate may have been revoked meanwhile
                    self.gated[p] = self.required[p];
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
            if let Some(chain) = &self.presented {
                let cert = Wire::Cert {
                    chain: chain.clone(),
                };
                let all: Vec<Out> = (0..self.nbrs.len())
                    .map(|p| Out {
                        to: p as Peer,
                        wire: cert.clone(),
                    })
                    .collect();
                self.send(all);
            }
        }
        Ok(())
    }
}
