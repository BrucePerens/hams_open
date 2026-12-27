# Story: YSF reflector link (ham_digital_modes)

As an operator, I want my relay to link to a Yaesu System Fusion reflector, so that I can hear and speak on a YSF room. This module is the protocol half: it reads and writes the reflector's UDP packets and keeps the link up. It does no I/O (the caller owns the socket and the clock) and does not decode the voice inside a packet.

## Packets

### `YsfPacket` [@ANCHOR: ham_digital_modes:YsfPacket]

One packet: a poll (the same packet carries the reflector's reply), an unlink, a status request, a status reply, or a 155-byte data packet. Layouts are in the module comment.

### `YsfPacket::encode` [@ANCHOR: ham_digital_modes:YsfPacket_encode]

Returns the bytes to send. Text fields are cut to their width, padded with spaces, and anything outside printable ASCII becomes `?`. **Signature:** `pub fn encode(&self) -> Vec<u8>`.

### `YsfPacket::parse` [@ANCHOR: ham_digital_modes:YsfPacket_parse]

Reads one datagram. The length must be exactly that of a packet with the tag; text fields must be printable ASCII and number fields digits. It never panics. **Signature:** `pub fn parse(buf: &[u8]) -> Result<YsfPacket, YsfParseError>`.

### `YsfData` [@ANCHOR: ham_digital_modes:YsfData]

A data packet: gateway, source and destination callsigns, a frame number 0 to 127, the end flag (bit 0 of the counter byte) and the 120-byte payload (one C4FM frame).

### `YsfParseError` [@ANCHOR: ham_digital_modes:YsfParseError]

`BadLength`, `UnknownTag` or `BadField`.

## The link

### `YsfLink` [@ANCHOR: ham_digital_modes:YsfLink]

One client's link to one reflector, with `YsfLinkState` [@ANCHOR: ham_digital_modes:YsfLinkState] (`Unlinked`, `Linking`, `Linked`) and the `YsfLinkAction` [@ANCHOR: ham_digital_modes:YsfLinkAction] each call returns (send these bytes, linked, received voice, lost, nothing).

### `YsfLink::start` [@ANCHOR: ham_digital_modes:YsfLink_start]

Begins linking to the reflector at the given address and returns the first poll.

### `YsfLink::send_data` [@ANCHOR: ham_digital_modes:YsfLink_send_data]

Voice or data to the reflector. Nothing is sent unless the link is `Linked` and the caller says the transmit gate is held; the gateway field is set to our callsign. **Signature:** `pub fn send_data(&mut self, data: YsfData, tx_gate_held: bool) -> YsfLinkAction`.

### `YsfLink::on_datagram` [@ANCHOR: ham_digital_modes:YsfLink_on_datagram]

Feeds in a datagram and its source address. Datagrams from any address other than the one given to `start` are ignored. The first poll reply makes the link `Linked`; voice is passed on only once linked; unparseable data and anything while unlinked is ignored.

### `YsfLink::tick` [@ANCHOR: ham_digital_modes:YsfLink_tick]

Polls every 5 seconds and reports `Lost` after 60 seconds with nothing heard.

### `YsfLink::stop` [@ANCHOR: ham_digital_modes:YsfLink_stop]

Returns the unlink packet once; nothing if already unlinked.


### `YsfParseError::fmt` [@ANCHOR: ham_digital_modes:ysf_parse_error_fmt]

The text of a parse error: wrong packet length, not a YSF packet, bad field. Verified by `bad_datagrams_are_refused_without_panicking` in `daemons/ham_digital_modes/src/ysf_reflector.rs`.

### `put_text` [@ANCHOR: ham_digital_modes:ysf_put_text]

A text field of fixed width, space padded on the right; longer text is cut, characters outside printable ASCII become `?`. Verified by `long_and_odd_text_is_cut_and_made_printable` in `daemons/ham_digital_modes/src/ysf_reflector.rs`.

### `get_text` [@ANCHOR: ham_digital_modes:ysf_get_text]

A text field read back: refused if any byte is not printable ASCII, trailing spaces dropped. Verified by `every_packet_kind_round_trips` in `daemons/ham_digital_modes/src/ysf_reflector.rs`.

### `get_number` [@ANCHOR: ham_digital_modes:ysf_get_number]

A decimal number field: refused when empty or holding anything but digits. Verified by `bad_datagrams_are_refused_without_panicking` in `daemons/ham_digital_modes/src/ysf_reflector.rs`.

*(Reference: `src/ysf_reflector.rs`)*
