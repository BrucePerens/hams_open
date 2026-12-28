# DMR modulator

`dmr_mod` turns DMR bursts into the frequency deviation an FM modulator should produce (ETSI TS 102 361-1). It keys no transmitter.

### `dmr_modulate` [@ANCHOR: ham_digital_modes:dmr_modulate]

One 30 ms slot (144 symbol times) per entry: a burst of 132 4FSK symbols and 12 of guard, or silence. The MMDVM oracle test feeds the output to MMDVM's simplex receiver.

### `rrc_shape` [@ANCHOR: ham_digital_modes:c4fm_rrc_shape]

The root raised cosine pulse shaper shared by the DMR and System Fusion modulators.
