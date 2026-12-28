//! QUAC (HAM-0029): the opening exchange and MAC-only packets of the radio profile, on a simulated half-duplex band. Nothing is
//! encrypted. Built here: hello packets, the client and server hello, packet keys, data packets with MAC tags, the replay rules of
//! section 5, the recovery of lost packets of section 7, changes of address, and a band that counts bytes and turnarounds. Not built: class 3,
//! attested objects, manifests and the web-browser helper.

pub mod band;
pub mod cache;
pub mod crypto;
pub mod files;
pub mod peer;
pub mod recovery;
pub mod session;
pub mod transfer;
pub mod trust;
pub mod udp;
pub mod wire;
