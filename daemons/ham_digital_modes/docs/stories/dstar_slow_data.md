# Story: D-STAR slow data text (ham_digital_modes)

As an operator, I want to see the text a D-STAR station sends with its voice, and send mine.

## `dstar_slow_scramble` [@ANCHOR: ham_digital_modes:dstar_slow_scramble]

XORs the three data bytes with `70 4F 93`; it undoes itself.

## `dstar_text_slow_data` [@ANCHOR: ham_digital_modes:dstar_text_slow_data]

The data bytes for one of the 21 frames of a superframe: sync in frame 0, the four 5-character blocks in frames 1 to 8, filler after. Text is cut or padded to 20; other than printable ASCII becomes a space.

## `DStarTextCollector` [@ANCHOR: ham_digital_modes:DStarTextCollector]

Keeps the blocks received in one transmission.

## `DStarTextCollector::push` [@ANCHOR: ham_digital_modes:DStarTextCollector_push]

Takes one frame; returns the message when all four blocks are present and it has changed. A lost frame drops only its block. It never panics.

## GPS stream and header replay

`dstar_gps_slow_data` [@ANCHOR: ham_digital_modes:dstar_gps_slow_data] and `dstar_header_slow_data` [@ANCHOR: ham_digital_modes:dstar_header_slow_data] give the frame data that sends a GPS sentence or repeats the radio header, built by [@ANCHOR: ham_digital_modes:dstar_slow_blocks]. `DStarSlowCollector` [@ANCHOR: ham_digital_modes:DStarSlowCollector] takes frames in turn: `push` [@ANCHOR: ham_digital_modes:DStarSlowCollector_push] returns each `DStarSlowItem` [@ANCHOR: ham_digital_modes:DStarSlowItem] it completes. GPS lines gather byte by byte [@ANCHOR: ham_digital_modes:DStarSlowCollector_gps_byte] up to 256 bytes; NMEA sentences must pass their checksum [@ANCHOR: ham_digital_modes:dstar_nmea_checksum_good]; D-PRS lines pass as received (their CRC is not checked). A header is delivered only with a good frame check sequence [@ANCHOR: ham_digital_modes:DStarSlowCollector_header_bytes].

*(Reference: `src/dstar_slow_data.rs`)*
