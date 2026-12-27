# Story: D-STAR reflector link (ham_digital_modes)

As an operator, I want my relay to link to a D-STAR reflector module over DExtra or DCS, so that I can hear and speak there. This module is the protocol half: packets and link keeping, no I/O, no vocoder. Layouts are in the module comment. DPlus is not implemented.

## `DStarProtocol` [@ANCHOR: ham_digital_modes:DStarProtocol]

`DExtra` or `Dcs`.

## `DStarVoice` [@ANCHOR: ham_digital_modes:DStarVoice]

One 20 ms frame: stream id, position 0 to 20, end flag, 9 AMBE bytes and 3 slow data bytes, passed through unchanged.

## `DStarLinkState` [@ANCHOR: ham_digital_modes:DStarLinkState]

`Unlinked`, `Linking` or `Linked`.

## `DStarLinkAction` [@ANCHOR: ham_digital_modes:DStarLinkAction]

What the caller does next: send bytes, linked, refused, lost, a received header, voice, or both (first DCS frame).

## `DStarLink` [@ANCHOR: ham_digital_modes:DStarLink]

One client link to one reflector module. The caller owns the socket and the clock.

## `dstar_call_field` [@ANCHOR: ham_digital_modes:dstar_call_field]

A callsign as sent: at most 7 printable characters, space padded, with a module letter or space eighth.

## `DStarLink::link_packet` [@ANCHOR: ham_digital_modes:DStarLink_link_packet]

The link or unlink request for the protocol.

## `DStarLink::start` [@ANCHOR: ham_digital_modes:DStarLink_start]

Remembers the reflector address and returns the link request.

## `DStarLink::stop` [@ANCHOR: ham_digital_modes:DStarLink_stop]

Returns the unlink request, or nothing when unlinked.

## `DStarLink::tick` [@ANCHOR: ham_digital_modes:DStarLink_tick]

Repeats an unanswered link request every 2 s and gives up after 30 s; sends a DExtra keepalive every 10 s; reports the link lost after 60 s of silence.

## `DStarLink::send_header` [@ANCHOR: ham_digital_modes:DStarLink_send_header]

Starts a transmission, only when linked and the transmit gate is held. The repeater fields become ours and the reflector's. An overlong or non-ASCII header field is an error.

## `DStarLink::send_voice` [@ANCHOR: ham_digital_modes:DStarLink_send_voice]

One frame of that transmission, only when linked, the gate is held and the stream id matches.

## `DStarLink::on_datagram` [@ANCHOR: ham_digital_modes:DStarLink_on_datagram]

Reads a datagram. Other source addresses and unrecognised bytes are ignored; it never panics. A DExtra header with a bad checksum (other than FF FF) is dropped.

## `dstar_dsvt_prefix` [@ANCHOR: ham_digital_modes:dstar_dsvt_prefix]

The fixed start of a DExtra header or voice packet.

## `dstar_read_voice` [@ANCHOR: ham_digital_modes:dstar_read_voice]

Reads sequence, AMBE and slow data from either protocol.

*(Reference: `src/dstar_reflector.rs`)*
