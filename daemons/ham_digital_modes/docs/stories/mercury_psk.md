<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
# Mercury PSK3 and PSKC frames

Part of the Mercury-compatible modem, `ham_digital_modes::mercury` (`mercury_modem.md` is the overview). Written from `docs/references/MERCURY_SPEC_PSK.md` (Mercury 1.9.27); samples in and out, no audio device, no PTT. `tools/mercury_oracle/diff.py --psk all` runs Mercury's own mpsk modem beside it (compiled from the Mercury tree at run time, nothing copied) and counts differences: both frames equal Mercury's to within 1 least significant bit, each decoder decodes the other's audio clean, with +30 and -60 Hz of dial offset and a dropped stretch, with and without a session seed, and the noise thresholds are within 1 dB (PSK3: ours 0 dB, Mercury -1 dB; PSKC -2 and -2). Tests: `src/mercury/psk_tests.rs`.

## `Psk` [@ANCHOR: mercury_psk_modem]

One frame type (`PSK3`, 133 payload bytes in 3.86 s; `PSKC`, 14 in 1.44 s): the layout (scrambling phases, markers, data cells, the bit permutation), the LDPC code from `data/mercury_psk_*.txt` (extracted from Mercury's tables, AGPL-3.0-or-later with the 17 USC 102(b) note), and the transmitter.

## `Psk::make_frame` [@ANCHOR: mercury_psk_make_frame]

The payload zero filled to the frame and its CRC-16, big-endian, XORed with the session seed.

## `Psk::modulate` [@ANCHOR: mercury_psk_modulate]

Three carriers (900, 1500, 2100 Hz) of 100 baud differential QPSK, staggered 0, 25 and 55 samples, with the 8 symbol lead-in, the marker symbols, six rounds of clip-and-band-pass peak reduction, scaled to a peak of 16384.

## `Rx` [@ANCHOR: mercury_psk_rx]

The streaming receiver: per carrier mix, low-pass, decimate by 5 and matched filter; a frame search that scores every start by the markers' products against the scrambling and the data's fourth powers; a decode (differential soft bits, LDPC, CRC with the seed or plain). It reports no sync: a frame is found once it has ended. `feed` returns every frame decoded; `reset` drops what is held.

## `Psk::demod` [@ANCHOR: mercury_psk_demod]

A fresh receiver over a buffer, the first frame in it.

## `burst_snr` [@ANCHOR: mercury_psk_burst_snr]

The marker reading on the scale of the other modes (the burst's S/N in 3 kHz), by the table of the spec.

## Pieces [@ANCHOR: mercury_psk_level] [@ANCHOR: mercury_psk_level_by_name]

`Level` is one frame type's constants; `level_by_name` finds it by its mode name.

## Transmit helpers [@ANCHOR: mercury_psk_pulse] [@ANCHOR: mercury_psk_tx_samples] [@ANCHOR: mercury_psk_clip] [@ANCHOR: mercury_psk_xorshift32]

The one-symbol raised-cosine pulse, the frame's length in samples, the clip-and-band-pass peak reducer, and the xorshift32 generator behind the phase scrambling.

## Receive steps [@ANCHOR: mercury_psk_rx_feed] [@ANCHOR: mercury_psk_rx_reset] [@ANCHOR: mercury_psk_decode_at]

`feed` takes samples and returns the frames decoded; `reset` drops held samples; `decode_at` decodes the frame at one start position.

## Construction [@ANCHOR: mercury_psk_new] [@ANCHOR: mercury_psk_layout] [@ANCHOR: mercury_psk_codeword] [@ANCHOR: mercury_psk_unit]

`Psk::new` builds a modem for one level: the layout (`Layout::new`: scrambling phases, marker and data cells, bit permutation) and the LDPC code. `codeword` is the payload, CRC and parity as the bits the layout places; `unit` scales a complex value to length one.

## Receiver construction and search [@ANCHOR: mercury_psk_rx_new] [@ANCHOR: mercury_psk_rx_step]

`Rx::new` makes an empty receiver for a modem. `step` looks for the next frame in the held samples and returns it decoded, or moves on.
