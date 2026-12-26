# ham_quac

QUAC (HAM-0029): the opening exchange and MAC-only data packets, connections that follow a change of address (section 7.6), and a simulated half-duplex band that measures bytes, turnarounds and airtime. See `docs/stories/ham_quac.md` for what each part guarantees and `ham_rfc/rfcs/HAM-0029-quac-transport.md` (hams_com) for the protocol. Nothing here encrypts anything, and no code here touches a radio.

Text sessions (section 17, the text channel that does what SSH is mostly used for) are in `src/session.rs`, carried directly on QUAC streams. The library starts no process: a server gives it a `SessionHost` and grants each callsign what it may start, which by default is nothing. `examples/support/pty_host.rs` is a host that runs programs on a pseudo-terminal and kills every process when the session or connection goes; `cargo run --offline --example text_session` runs a shell through it on the simulated band. There is no password login, and everything in a session is public.

Files (section 18) are copied like `scp`: `GET`, `PUT`, `DELETE` and listing with continuation, a SHA-256 check and permissions by callsign (nothing by default). `cargo run --bin quac_cp` shows the usage; `quac_cp` is the only part that opens a UDP socket, and that binding has not been run against a live link.

Lost packets are recovered as section 7 says. A driver calls `carrier` when it hears a transmission, hands in the packets, and calls `poll` when the transmission has ended and at `deadline`. `cargo test --offline` runs everything.
