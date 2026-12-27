# Story: the DMR master link over UDP (ham_digital_modes)

As the relay, I want one object that holds the socket to a DMR master, so that all I do is poll it. Tested with a fake master on loopback; never connected to a real network.

### `DmrClient` [@ANCHOR: ham_digital_modes:DmrClient]

One UDP socket around a `DmrLink`. Verified by `links_to_a_loopback_master_passes_data_both_ways_and_closes`.

### `DmrClient::connect` [@ANCHOR: ham_digital_modes:DmrClient_connect]

Opens the socket and sends the login with the operator's own DMR ID and password. Verified by `links_to_a_loopback_master_passes_data_both_ways_and_closes`.

### `DmrClient::poll` [@ANCHOR: ham_digital_modes:DmrClient_poll]

Waits for one datagram, answers it, does the timed work (ping, time-out) and returns the event. Verified by `a_wrong_password_is_refused`.

### `DmrClient::send` [@ANCHOR: ham_digital_modes:DmrClient_send]

Sends a burst only when linked and the transmit gate is held. Verified by `links_to_a_loopback_master_passes_data_both_ways_and_closes`.

### `DmrClient::close` [@ANCHOR: ham_digital_modes:DmrClient_close]

Sends the closing packet. Verified by `links_to_a_loopback_master_passes_data_both_ways_and_closes`.

### `DmrClient::act` [@ANCHOR: ham_digital_modes:DmrClient_act]

Carries out a send and passes any other action back. Verified by `links_to_a_loopback_master_passes_data_both_ways_and_closes`.
