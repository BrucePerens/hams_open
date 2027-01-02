# Project 25 Phase 1 on the air, at baseband

`p25_frame` builds and reads the data units (header, link data units 1 and 2, terminator,
one block trunking unit), `p25_fec` holds their
codes and `p25_c4fm` is the modem: `p25_c4fm_modulate` gives the wanted FM deviation in hertz,
`p25_c4fm_demodulate` takes a discriminator's output. Nothing here keys a transmitter or touches a radio.

Voice is not decoded: each link data unit carries its nine IMBE frames as the 144 coded bits each, in and out.
Of a trunking unit only the first block (TSBK) is built and read; its opcode's arguments are handed over as 8 bytes.
Packet and terminator-with-link-control units are recognised by their network identifier but not decoded.

Checked, with `tools/mmdvm_oracle` (test only): the header, both link data units and the terminator are bit for bit
what MMDVMHost builds, and so are 200 one block trunking units; MMDVM's firmware receives our header and link data units and we receive what it transmits,
over 24 kHz baseband. Not checked against a radio: the deviation in hertz and the polarity.

Modem (`src/p25_c4fm.rs`): [@ANCHOR: ham_digital_modes:P25DemodFrame], [@ANCHOR: ham_digital_modes:p25_pulse_table], [@ANCHOR: ham_digital_modes:p25_pulse], [@ANCHOR: ham_digital_modes:p25_level], [@ANCHOR: ham_digital_modes:p25_c4fm_modulate], [@ANCHOR: ham_digital_modes:p25_integrate], [@ANCHOR: ham_digital_modes:p25_at], [@ANCHOR: ham_digital_modes:p25_fit], [@ANCHOR: ham_digital_modes:p25_slice], [@ANCHOR: ham_digital_modes:p25_c4fm_demodulate].

Codes (`src/p25_fec.rs`): [@ANCHOR: ham_digital_modes:p25_gf64], [@ANCHOR: ham_digital_modes:p25_gf64_mul], [@ANCHOR: ham_digital_modes:p25_gf64_inv], [@ANCHOR: ham_digital_modes:p25_bch_generator], [@ANCHOR: ham_digital_modes:p25_nid_table], [@ANCHOR: ham_digital_modes:p25_nid_encode], [@ANCHOR: ham_digital_modes:p25_nid_decode], [@ANCHOR: ham_digital_modes:p25_rs_encode], [@ANCHOR: ham_digital_modes:p25_rs_decode], [@ANCHOR: ham_digital_modes:p25_hamming_checks], [@ANCHOR: ham_digital_modes:p25_hamming_encode], [@ANCHOR: ham_digital_modes:p25_hamming_decode], [@ANCHOR: ham_digital_modes:p25_golay18_encode], [@ANCHOR: ham_digital_modes:p25_golay18_decode], [@ANCHOR: ham_digital_modes:p25_lsd_encode], [@ANCHOR: ham_digital_modes:p25_lsd_decode].

Data units (`src/p25_frame.rs`): [@ANCHOR: ham_digital_modes:P25Voice] (one voice frame's 144 coded bits), [@ANCHOR: ham_digital_modes:P25Duid], [@ANCHOR: ham_digital_modes:P25Header], [@ANCHOR: ham_digital_modes:P25EncryptionSync], [@ANCHOR: ham_digital_modes:p25_group_call], [@ANCHOR: ham_digital_modes:P25Body], [@ANCHOR: ham_digital_modes:P25Frame], [@ANCHOR: ham_digital_modes:p25_is_status], [@ANCHOR: ham_digital_modes:p25_get], [@ANCHOR: ham_digital_modes:p25_put], [@ANCHOR: ham_digital_modes:p25_bits_of], [@ANCHOR: ham_digital_modes:p25_value_of], [@ANCHOR: ham_digital_modes:p25_hexbits], [@ANCHOR: ham_digital_modes:p25_octets], [@ANCHOR: ham_digital_modes:p25_frame_start], [@ANCHOR: ham_digital_modes:p25_header_frame], [@ANCHOR: ham_digital_modes:p25_ldu_frame], [@ANCHOR: ham_digital_modes:p25_ldu1_frame], [@ANCHOR: ham_digital_modes:p25_ldu2_frame], [@ANCHOR: ham_digital_modes:p25_terminator_frame], [@ANCHOR: ham_digital_modes:p25_read_nid], [@ANCHOR: ham_digital_modes:p25_parse_ldu], [@ANCHOR: ham_digital_modes:p25_rs_octets], [@ANCHOR: ham_digital_modes:p25_parse].

Unit identifiers: [@ANCHOR: ham_digital_modes:p25_duid_from_code], [@ANCHOR: ham_digital_modes:p25_duid_frame_len].

Trunking: [@ANCHOR: ham_digital_modes:P25Tsbk], [@ANCHOR: ham_digital_modes:p25_tsbk_bytes], [@ANCHOR: ham_digital_modes:p25_tsbk_from_bytes], [@ANCHOR: ham_digital_modes:p25_tsbk_frame], and its rate 1/2 trellis code: [@ANCHOR: ham_digital_modes:p25_trellis_points], [@ANCHOR: ham_digital_modes:p25_trellis_next], [@ANCHOR: ham_digital_modes:p25_trellis_positions], [@ANCHOR: ham_digital_modes:p25_trellis_encode], [@ANCHOR: ham_digital_modes:p25_trellis_decode].
