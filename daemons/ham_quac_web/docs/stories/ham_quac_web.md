# A web page on a small device, over QUAC only

A device maker gives a few routes and a certificate, and has a web interface reachable as a `ham://` site. No older protocol is spoken.

- [@ANCHOR: quac_web_answer] A route matches the method and the exact path; the handler is given the verified callsign, the query and the body. `HEAD` is `GET` without the body; an unknown path is 404, a known path with another method 405, and a request that does not parse 400. The crate grants and refuses nothing by callsign: the handler does.
- [@ANCHOR: quac_web_attach] A program that drives its own `ham_quac` server puts the site on it.
- [@ANCHOR: quac_web_serve] A site is served on one UDP socket by one thread, for every connection.
