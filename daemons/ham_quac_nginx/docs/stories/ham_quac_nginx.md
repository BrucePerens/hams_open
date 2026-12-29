# An nginx site that also answers ham://

A site operator loads one module and adds one line, and radio stations read the site over QUAC.

- [@ANCHOR: quac_nginx_directive] `quac_serve` names the UDP address, the `ham://` name, the certificate files and the HTTP address of the site; files that do not make a valid identity stop nginx from starting.
- [@ANCHOR: quac_nginx_start] One thread in one worker owns the UDP port; after a reload it takes the port over when the old worker has gone.
- [@ANCHOR: quac_nginx_answer] A `GET` or `HEAD` is asked of the site over HTTP and the status, type, location and body are relayed. Other methods are 405, a malformed request 400, and a site that is down, slow or answers too much 502.
- [@ANCHOR: quac_nginx_words] The directive's file names are taken from the configuration directory, as nginx's own are.
- [@ANCHOR: quac_nginx_read] The certificate files and both addresses are checked while the configuration is read.
- [@ANCHOR: quac_nginx_serve] A port still held, as by the old worker at a reload, is tried again until it is free.
- [@ANCHOR: quac_nginx_fetch] The site is asked with HTTP/1.0, so the body is never chunked.
