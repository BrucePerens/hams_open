# Story: DMR control signalling (ham_digital_modes)

As an operator, I want to know what a control block on the channel says: who is calling whom, an emergency, a radio
check.

`dmr_csbk_parse` [@ANCHOR: ham_digital_modes:dmr_csbk_parse] reads a CSBK's 12 bytes into a `DmrCsbk`
[@ANCHOR: ham_digital_modes:DmrCsbk] with a `DmrCsbkInfo` [@ANCHOR: ham_digital_modes:DmrCsbkInfo] for the standard
opcodes: downlink activate, private call request and answer, preamble, refusal, call alert and its acknowledgement,
radio check, emergency. A maker's own feature set is reported as `Other`.

The field layout was read from MMDVMHost; the tests use hand-built blocks. Not checked against a radio.
