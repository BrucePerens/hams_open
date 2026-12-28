# Story: the System Fusion reflector link over UDP (ham_digital_modes)

As the relay, I want one object that holds the socket to a YSF reflector, so that all I do is poll it. Tested with a fake reflector on loopback; never connected to a real network.

### `YsfClient` [@ANCHOR: ham_digital_modes:YsfClient]

One UDP socket around a `YsfLink`. Verified by `links_to_a_loopback_reflector_passes_frames_both_ways_and_closes`.

### `YsfClient::connect` [@ANCHOR: ham_digital_modes:YsfClient_connect]

Opens the socket and sends the first poll with the operator's own callsign. Verified by `links_to_a_loopback_reflector_passes_frames_both_ways_and_closes`.

### `YsfClient::poll` [@ANCHOR: ham_digital_modes:YsfClient_poll]

Waits for one datagram, does the timed work (poll, time-out) and returns the event. Verified by `links_to_a_loopback_reflector_passes_frames_both_ways_and_closes`.

### `YsfClient::send` [@ANCHOR: ham_digital_modes:YsfClient_send]

Sends a frame only when linked and the transmit gate is held. Verified by `links_to_a_loopback_reflector_passes_frames_both_ways_and_closes`.

### `YsfClient::close` [@ANCHOR: ham_digital_modes:YsfClient_close]

Sends the unlink. Verified by `links_to_a_loopback_reflector_passes_frames_both_ways_and_closes`.

### `YsfClient::act` [@ANCHOR: ham_digital_modes:YsfClient_act]

Carries out a send and passes any other action back. Verified by `links_to_a_loopback_reflector_passes_frames_both_ways_and_closes`.
