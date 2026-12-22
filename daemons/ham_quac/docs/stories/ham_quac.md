# QUAC (HAM-0029), the opening exchange and MAC-only packets

The code of HAM-0029 sections 3 to 6 on a simulated half-duplex band (no socket, no radio, nothing encrypted). Built: hello packets, the client and server hello, packet keys, data packets with 8-byte tags, the replay and amplification rules of sections 5 and 6, and a band that counts bytes and turnarounds. Not built: acknowledgements, quiet timers and flights (section 7), class 3, attested objects, manifests, the web-browser helper, result 4 (answered by a cache).

- [@ANCHOR: quac_band_opening_bytes] Hello-packet bytes in one direction, less the request the hellos carried: the 'opening' that the table of HAM-0029 16.5 counts.
- [@ANCHOR: quac_band_send] The band records every packet of a transmission with its direction, length and whether it is a hello; it counts bytes, turnarounds (client to server and back) and airtime at a given bit rate.
- [@ANCHOR: quac_channel_open] A data packet is taken only with a correct 8-byte tag, a packet number not yet accepted and not more than 1024 below the highest accepted; anything else is dropped without an answer. An unknown frame under a correct tag is a fault.
- [@ANCHOR: quac_channel_seal] A data packet is the type byte 0x40, the 4-byte packet number (each direction counts from zero), the frames and the tag of the sender's key.
- [@ANCHOR: quac_client_conn_on_data] The client keeps the bytes of each response stream; a packet that fails the channel check is dropped. A response begins with its class byte, which is not part of the body.
- [@ANCHOR: quac_client_conn_send_request] A request the server did not act on in the hello (or any later one) is sent as an ordinary stream, numbered 4, 8, ... for the client.
- [@ANCHOR: quac_client_hello_decode] A client hello with a reserved flag bit set, a callsign that is not upper case, a server name that is not lower case, a short field or trailing bytes is dropped.
- [@ANCHOR: quac_client_hello_encode] The fields of HAM-0029 4.1 in order, callsign first, the 64-byte signature last over the label `QUAC client`, the version and every byte before it.
- [@ANCHOR: quac_client_on_packet] A server hello is accepted only for the hello it answers, with the server's chain valid at the client's own time, its callsign the one in the certificate, a key share on the curve and a signature over the hash of the client hello; anything else is dropped and the client goes on waiting.
- [@ANCHOR: quac_client_open] The first hello carries the whole certificate, a new key share, the client's time (zero without a clock) and the request, and is cut into hello packets.
- [@ANCHOR: quac_fetch] One request over the band: the opening, the server's flight, and a second request as an ordinary stream when the server answered 'accepted but not acted on'.
- [@ANCHOR: quac_hello_packets] A hello is cut into packets of at most 1200 bytes, each with the version, the destination and source identifiers, an offset and the total length; the parts may arrive in any order.
- [@ANCHOR: quac_is_idempotent] GET, HEAD and OPTIONS with no body are idempotent; every other request, and anything malformed, is not.
- [@ANCHOR: quac_server_client_hello] The server drops a hello it cannot verify; sends the stored flight again for a remembered key share (at most 4 times to the same address, none once a packet with a correct tag arrived, at most three times its size to another address) and never acts twice; acts on a non-idempotent request in a hello only with a clock, a client time in the window, two windows of uptime and a new key share; refuses a wrong callsign or server name with result 3.
- [@ANCHOR: quac_server_handle] One UDP payload in, the packets to send out: client hellos and data packets are handled, every other type is dropped.
- [@ANCHOR: quac_server_hello_decode] A server hello with a bad result, a reserved flag bit or trailing bytes is dropped; result 2 ends after the result byte.
- [@ANCHOR: quac_server_hello_encode] The fields of HAM-0029 4.2 in order; the unsigned 'certificate wanted' answer is 22 bytes in its packet.
- [@ANCHOR: quac_server_on_data] A data packet is tried against the connections held for its address; the one whose key fits takes it, and a request stream that ends is answered on the same stream.
- [@ANCHOR: quac_sign] Signatures are deterministic ECDSA P-256 with SHA-256 (RFC 6979), 64 bytes.
- [@ANCHOR: quac_tag8] The tag is the first 8 bytes of HMAC-SHA256 under the sender's key for its direction.
- [@ANCHOR: quac_trust_add_crl] A revocation list is taken only when a pinned root or an intermediate on hand signed it; none held means nothing is revoked.
- [@ANCHOR: quac_trust_status_ok] A chain verified earlier is still acceptable at a later time only if that time is before its earliest expiry and none of its certificates is on a list held.
- [@ANCHOR: quac_trust_verify] A chain counts when it reaches a pinned root with every certificate valid at the verifier's own time, none revoked, a P-256 end key and exactly one callsign; the time a signer writes is never used.
