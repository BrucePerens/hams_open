//! QUAC (HAM-0029): the opening exchange and MAC-only packets of the radio profile, on a simulated half-duplex band. Nothing is
//! encrypted. Built here: hello packets, the client and server hello, packet keys, data packets with MAC tags, the replay rules of
//! section 5, and a band that counts bytes and turnarounds. Not built: acknowledgements, timers and flights (section 7), class 3,
//! attested objects, manifests and the web-browser helper.

pub mod band;
pub mod crypto;
pub mod peer;
pub mod testkit;
pub mod trust;
pub mod wire;
