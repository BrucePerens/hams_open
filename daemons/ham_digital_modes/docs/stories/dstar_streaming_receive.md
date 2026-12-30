# Story: D-STAR receive as the audio arrives (ham_digital_modes)

As an operator, I want to see who is calling while the transmission is still going on.

`DStarGmskStream` [@ANCHOR: ham_digital_modes:DStarGmskStream] turns discriminator audio into bits as it comes:
[@ANCHOR: ham_digital_modes:dstar_gmsk_stream_new], [@ANCHOR: ham_digital_modes:dstar_gmsk_stream_push],
[@ANCHOR: ham_digital_modes:dstar_gmsk_stream_finish], [@ANCHOR: ham_digital_modes:dstar_gmsk_stream_take],
[@ANCHOR: ham_digital_modes:dstar_gmsk_stream_clock]. It gives the same bits as `dstar_gmsk_demod`, one offset block late.

`DStarReceiver` [@ANCHOR: ham_digital_modes:DStarReceiver] turns those bits into the same events as `dstar_receive`:
[@ANCHOR: ham_digital_modes:dstar_receiver_default], [@ANCHOR: ham_digital_modes:dstar_receiver_push],
[@ANCHOR: ham_digital_modes:dstar_receiver_finish], [@ANCHOR: ham_digital_modes:dstar_receiver_step], holding its place in
[@ANCHOR: ham_digital_modes:DStarStreamState].

Not built: feeding it from the relay's audio. Not checked against a radio.
