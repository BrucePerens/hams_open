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

*(Reference: `src/dstar_slow_data.rs`)*
