# ham_quac

QUAC (HAM-0029): the opening exchange and MAC-only data packets, connections that follow a change of address (section 7.6), and a simulated half-duplex band that measures bytes, turnarounds and airtime. See `docs/stories/ham_quac.md` for what each part guarantees and `ham_rfc/rfcs/HAM-0029-quac-transport.md` (hams_com) for the protocol. Nothing here encrypts anything, and no code here touches a radio.

Lost packets are recovered as section 7 says. A driver calls `carrier` when it hears a transmission, hands in the packets, and calls `poll` when the transmission has ended and at `deadline`. `cargo test --offline` runs everything.
