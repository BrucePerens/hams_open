# ham_quac

QUAC (HAM-0029): the opening exchange and MAC-only data packets, connections that follow a change of address (section 7.6), and a simulated half-duplex band that measures bytes, turnarounds and airtime. See `docs/stories/ham_quac.md` for what each part guarantees and `ham_rfc/rfcs/HAM-0029-quac-transport.md` (hams_com) for the protocol. Nothing here encrypts anything, and no code here touches a radio.

`cargo test --offline` runs everything.
