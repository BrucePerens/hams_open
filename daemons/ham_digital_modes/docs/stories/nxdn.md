# NXDN on the air, at baseband

`nxdn_frame` builds and reads the 4800 bit/s traffic channel frames (link information, SACCH, FACCH1, user data
channel, scrambler, voice call message) and `nxdn_c4fm` is the modem. Nothing here keys a transmitter.

Voice is not decoded: a voice half carries its 144 coded AMBE+2 bits, in and out. The control channel (RCCH) and the
9600 bit/s channel are not built.

Checked, with `tools/mmdvm_oracle` (test only): frames are bit for bit what MMDVMHost builds; MMDVM's firmware
receives ours (through its matched filters) and we receive what it transmits, over 24 kHz baseband. One difference:
MMDVMHost's user data encoder reads its three last tail bits past the end of its buffer, so five air bits of its user
data frames vary; ours sends the zero tail. Not checked against a radio: the deviation in hertz and the polarity.

Modem (`src/nxdn_c4fm.rs`): [@ANCHOR: ham_digital_modes:NxdnDemodFrame], [@ANCHOR: ham_digital_modes:nxdn_pulse_table], [@ANCHOR: ham_digital_modes:nxdn_pulse], [@ANCHOR: ham_digital_modes:nxdn_level], [@ANCHOR: ham_digital_modes:nxdn_c4fm_modulate], [@ANCHOR: ham_digital_modes:nxdn_matched_filter], [@ANCHOR: ham_digital_modes:nxdn_c4fm_demodulate].

Frames (`src/nxdn_frame.rs`): [@ANCHOR: ham_digital_modes:NxdnLich], [@ANCHOR: ham_digital_modes:nxdn_lich_to_byte], [@ANCHOR: ham_digital_modes:nxdn_lich_from_byte], [@ANCHOR: ham_digital_modes:NxdnHalf], [@ANCHOR: ham_digital_modes:NxdnSacch], [@ANCHOR: ham_digital_modes:NxdnBody], [@ANCHOR: ham_digital_modes:NxdnVoiceCall], [@ANCHOR: ham_digital_modes:nxdn_vcall_encode], [@ANCHOR: ham_digital_modes:nxdn_vcall_parse], [@ANCHOR: ham_digital_modes:nxdn_bit], [@ANCHOR: ham_digital_modes:nxdn_set], [@ANCHOR: ham_digital_modes:nxdn_scramble], [@ANCHOR: ham_digital_modes:nxdn_crc], [@ANCHOR: ham_digital_modes:nxdn_conv_outputs], [@ANCHOR: ham_digital_modes:NxdnCode], [@ANCHOR: ham_digital_modes:nxdn_interleave], [@ANCHOR: ham_digital_modes:nxdn_code_encode], [@ANCHOR: ham_digital_modes:nxdn_code_decode], [@ANCHOR: ham_digital_modes:nxdn_to_bits], [@ANCHOR: ham_digital_modes:nxdn_to_bytes], [@ANCHOR: ham_digital_modes:nxdn_frame_build], [@ANCHOR: ham_digital_modes:nxdn_read_lich], [@ANCHOR: ham_digital_modes:nxdn_parse].
