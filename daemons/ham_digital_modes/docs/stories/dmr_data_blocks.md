# Story: DMR data blocks (ham_digital_modes)

As an operator, I want the data a DMR station sends, at each of its three code rates, not only its call control.

`dmr_burst_decode` returns `Data12` (rate 1/2 and multi block continuations), `Data34` (rate 3/4) or `Data1`
(rate 1). The bytes are the burst's; assembling blocks into a message and checking its CRC is the data layer's work,
which is not built.

Rate 3/4 is a trellis code: `dmr_trellis34_encode` [@ANCHOR: ham_digital_modes:dmr_trellis34_encode] and
`dmr_trellis34_decode` [@ANCHOR: ham_digital_modes:dmr_trellis34_decode] (Viterbi over symbol levels
[@ANCHOR: ham_digital_modes:dmr_trellis_distance], refuses a block too far from any path), over the dibit order of [@ANCHOR: ham_digital_modes:dmr_trellis_interleave_order].

Checked: rate 1/2 and 3/4 coding against MMDVMHost (`tools/dmr_host_oracle`, test only). Rate 1's pad bit position
follows the standard and has no second implementation to check it. Not checked against a radio.
