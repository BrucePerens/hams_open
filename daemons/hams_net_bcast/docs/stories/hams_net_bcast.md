# Hams.com Net reliable broadcast (shared crate)

The part of the reliable-broadcast design (`docs/design/hams-net-reliable-broadcast.md` in hams_shared, sections 1.2 and 2.2) that the relay and the node packages share. No networking: the caller resolves the signing certificate (chain, CRL) into a `Signer`, supplies the clock and does the HTTP fetches. Decisions D1 to D11 are built to the recommended answers.

- [@ANCHOR: hams_net_bcast_channel_id] A channel id is `SHA-256("hams-bcast-v1\0" || namespace || 0x00 || name)[0..16]`.
- [@ANCHOR: hams_net_bcast_message] A message carries channel, namespace and name, `seq`, `issued_at`, publisher callsign, the SHA-256 of the whole new file, a one-byte `delta_format` (0 whole file or head, 1 zstd patch-from), the signing certificate's fingerprint, the payload and the signature.
- [@ANCHOR: hams_net_bcast_signing_bytes] The publisher signs every field but the signature, with the SHA-256 of the payload in its place.
- [@ANCHOR: hams_net_bcast_encode] Fixed wire layout, strings and signature with 2-byte lengths, payload with a 4-byte length.
- [@ANCHOR: hams_net_bcast_decode] A short message, trailing bytes or a payload above 64 KiB is refused.
- [@ANCHOR: hams_net_bcast_signer] The signing certificate as the caller resolved it: serial, validity and P-256 key.
- [@ANCHOR: hams_net_bcast_reject] The reasons a message is dropped.
- [@ANCHOR: hams_net_bcast_verify_envelope] The signature is checked first, then the channel hash, the certificate validity at `issued_at`, and `issued_at` no more than 24 hours ahead of the receiver (skipped for a CRL message).
- [@ANCHOR: hams_net_bcast_seq_accept] `seq` is kept per channel and certificate serial: the same serial needs a higher `seq`; a different serial is accepted only with a later `notBefore` (a rotated certificate), and an older certificate is refused.
- [@ANCHOR: hams_net_bcast_apply_delta] A zstd patch-from is applied to the held bytes with the window capped at 8 MiB and the output at 1 MiB.
- [@ANCHOR: hams_net_bcast_action] The outcome of a message: dropped, a verified new file to store, or a fetch of the whole file.
- [@ANCHOR: hams_net_bcast_receive] Envelope, then seq, then the delta (format 1, only on exactly `seq - 1`) or whole file, then the hash. A gap, a missing base, an unknown format, a head or a hash mismatch becomes a fetch.
- [@ANCHOR: hams_net_bcast_file_matches] A whole file, rebuilt or fetched, must hash to the announced SHA-256 and be at most 1 MiB.
- [@ANCHOR: hams_net_bcast_channel_id_type] `ChannelId`: the 16 bytes of a channel id.
- [@ANCHOR: hams_net_bcast_cursor] `Cur`: a read position over the wire bytes (the unread rest); every read is length-checked.
- [@ANCHOR: hams_net_bcast_seen] `Seen`: what a node stored for a channel: the signing certificate's serial and `notBefore`, and the highest accepted `seq`.
- [@ANCHOR: hams_net_bcast_seq_table] `SeqTable`: one `Seen` per channel.
- [@ANCHOR: hams_net_bcast_held] `Held`: the version a subscriber holds, its `seq` and its bytes.
- [@ANCHOR: hams_net_bcast_cursor_take] `Cur::take`: the next n bytes, `None` if fewer remain.
- [@ANCHOR: hams_net_bcast_cursor_arr] `Cur::arr`: the next N bytes as a fixed array.
- [@ANCHOR: hams_net_bcast_cursor_u16] `Cur::u16`: a big-endian 2-byte length.
- [@ANCHOR: hams_net_bcast_cursor_string] `Cur::string`: a length-prefixed UTF-8 string.

The zstd command line (`--patch-from`) and the Rust `zstd` crate are tested against each other in both directions (`tests/bcast.rs`).
