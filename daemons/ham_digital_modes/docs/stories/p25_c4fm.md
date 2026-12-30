# Project 25 Phase 1 on the air, at baseband

`p25_frame` builds and reads the data units (header, link data units 1 and 2, terminator), `p25_fec` holds their
codes and `p25_c4fm` is the modem: `p25_c4fm_modulate` gives the wanted FM deviation in hertz,
`p25_c4fm_demodulate` takes a discriminator's output. Nothing here keys a transmitter or touches a radio.

Voice is not decoded: each link data unit carries its nine IMBE frames as the 144 coded bits each, in and out.
Trunking, packet and terminator-with-link-control units are recognised by their network identifier but not decoded.

Checked, with `tools/mmdvm_oracle` (test only): the header, both link data units and the terminator are bit for bit
what MMDVMHost builds; MMDVM's firmware receives our header and link data units and we receive what it transmits,
over 24 kHz baseband. Not checked against a radio: the deviation in hertz and the polarity.
