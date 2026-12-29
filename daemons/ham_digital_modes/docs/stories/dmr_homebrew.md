# Story: DMR master link (ham_digital_modes)

As an operator, I want my relay to link to a DMR network master (Brandmeister, TGIF, DMR+) the way a hotspot does, so that I can hear and speak on a talkgroup. This module is the protocol half: the Homebrew UDP packets and the login, the keep-alive and the voice pass-through. It does no I/O (the caller owns the socket and the clock) and does not decode the DMR burst inside a packet. The DMR id and the password are the member's own.

## Packets

### `DmrPacket` [@ANCHOR: ham_digital_modes:DmrPacket]

One packet: login, ack, auth, config, nak, ping, pong, close, master closing, or a 55-byte voice/data packet (53 bytes without the BER and RSSI trailer is accepted too). Layouts are in the module comment.

### `DmrPacket::encode` [@ANCHOR: ham_digital_modes:DmrPacket_encode]

Returns the bytes to send. Text fields of the config are cut to width, space padded, and anything outside printable ASCII becomes `?`. **Signature:** `pub fn encode(&self) -> Vec<u8>`.

### `DmrPacket::parse` [@ANCHOR: ham_digital_modes:DmrPacket_parse]

Reads one datagram; the length must be exactly that of the tagged packet. It never panics. The config packet is encode-only. **Signature:** `pub fn parse(buf: &[u8]) -> Result<DmrPacket, DmrParseError>`.

### `DmrData` [@ANCHOR: ham_digital_modes:DmrData]

A voice or data burst: sequence, 24-bit source and destination ids, repeater id, flags (slot, private call, frame type), stream id and the 33-byte burst.

### `DmrConfig` [@ANCHOR: ham_digital_modes:DmrConfig]

The hotspot description sent once after authenticating (callsign, frequencies, colour code, location text, slots, software id).

### `DmrParseError` [@ANCHOR: ham_digital_modes:DmrParseError]

`BadLength` or `UnknownTag`.

### `dmr_sha256` [@ANCHOR: ham_digital_modes:dmr_sha256]

SHA-256, used for the master's login challenge (hash of the master's 4-byte salt followed by the password). **Signature:** `pub fn dmr_sha256(data: &[u8]) -> [u8; 32]`.

## The link

### `DmrLink` [@ANCHOR: ham_digital_modes:DmrLink]

One client's link to one master, with `DmrLinkState` [@ANCHOR: ham_digital_modes:DmrLinkState] (`Unlinked`, `LoggingIn`, `Authenticating`, `Configuring`, `Linked`) and the `DmrLinkAction` [@ANCHOR: ham_digital_modes:DmrLinkAction] each call returns (send these bytes, linked, received voice, refused, lost, nothing).

### `DmrLink::start` [@ANCHOR: ham_digital_modes:DmrLink_start]

Begins linking to the master at the given address and returns the login.

### `DmrLink::stop` [@ANCHOR: ham_digital_modes:DmrLink_stop]

Returns the close packet, or nothing when not started.

### `DmrLink::tick` [@ANCHOR: ham_digital_modes:DmrLink_tick]

Pings every 5 seconds once linked; after 30 seconds without any packet from the master the link is lost.

### `DmrLink::on_datagram` [@ANCHOR: ham_digital_modes:DmrLink_on_datagram]

Feeds in a datagram and its source. Datagrams from any address other than the master's, unparseable data and anything while unlinked are ignored. A salt ack answers with the hashed auth, the next ack with the config, the last ack makes the link `Linked`; a nak refuses; voice is passed up only once linked.

### `DmrLink::send_data` [@ANCHOR: ham_digital_modes:DmrLink_send_data]

Voice or data to the master. Nothing is sent unless the link is `Linked` and the caller says the transmit gate is held; the repeater id is set to ours.

## Internal helpers

- `put` (dmr_homebrew.rs): Appends a text to a packet as a fixed-width field: cut to the width, padded with spaces, non-ASCII and control characters shown as `?`.
  Verified by `put_pads_truncates_and_masks_a_text_field` in the module's tests.
  *(Reference: `src/dmr_homebrew.rs` -> `[@ANCHOR: ham_digital_modes:dmr_put_field]`)*
