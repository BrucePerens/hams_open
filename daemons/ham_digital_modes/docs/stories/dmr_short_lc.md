# Story: DMR short link control (ham_digital_modes)

As an operator, I want to know from a repeater which of its two slots is busy.

`dmr_short_lc_decode` [@ANCHOR: ham_digital_modes:dmr_short_lc_decode] reads the 68 bits gathered from four CACH
fragments into a `DmrShortLc` [@ANCHOR: ham_digital_modes:DmrShortLc]; `dmr_short_lc_encode`
[@ANCHOR: ham_digital_modes:dmr_short_lc_encode] makes them; `dmr_short_lc_crc`
[@ANCHOR: ham_digital_modes:dmr_short_lc_crc] is its CRC-8. The interleave is [@ANCHOR: ham_digital_modes:dmr_short_lc_air_position] and a row's checks
[@ANCHOR: ham_digital_modes:dmr_short_lc_syndrome]. Checked against MMDVMHost (`tools/dmr_host_oracle`).

Not built: taking the fragments out of the CACH (its access type bits and interleaving). Not checked against a radio.
