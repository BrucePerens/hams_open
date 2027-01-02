#!/usr/bin/env python3
# Copyright © Bruce Perens K6BP. AGPL-3.0.
"""Production's front end in front of a test Odoo: the deployed nginx configuration, re-addressed to this run.

hams1 answers port 443 with an SNI stream router (sni-router/), which hands hams.com and static.hams.com to the TLS
server (apex-direct/), which proxies to the origin layer on 8085 (hams-tunnel-origin.conf and the static origin).
Every file is hams_com's own; only addresses, certificate paths and ban lists are replaced. The certificate is made for
the run and thrown away.

Used twice: prefork_stage.py serves the prefork Odoo through the whole chain, and `test.py --nginx-front` makes the
browser tests' TLS proxy (zero_sudo/tests/common.py) this nginx instead of socat.
"""
import base64
import hashlib
import os
import subprocess

ORIGIN_CONF = os.path.join("nginx", "prod", "hams-tunnel-origin.conf")
STATIC_CONF = os.path.join("static-origin", "hams-z-static-origin.conf")
APEX_CONF = os.path.join("apex-direct", "hams-apex-direct.conf")
ROUTER_CONF = os.path.join("sni-router", "hams-sni-router.conf")
NAMES = ("hams.com", "www.hams.com", "static.hams.com")
STREAM_MODULE = "/usr/lib/nginx/modules/ngx_stream_module.so"
# The router's default backends this run has nothing behind: port 1 refuses.
DEAD = "127.0.0.1:1"


# [@ANCHOR: front_end:readdress]
def readdress(path, replacements):
    """The file's text with each (old, new) applied; an `old` the file no longer holds is an error, not a silent miss."""
    with open(path, encoding="utf-8") as handle:
        text = handle.read()
    for old, new in replacements:
        if old not in text:
            raise RuntimeError("%s no longer says %r; it cannot be re-addressed for a test" % (path, old))
        text = text.replace(old, new)
    return text


def _prod(origin_conf, name):
    return os.path.join(os.path.dirname(origin_conf), name)


# [@ANCHOR: front_end:origin_servers]
def origin_servers(origin_conf, listen, odoo, gevent, access_log, static=True, files=None):
    """The 8085 layer: the tunnel origin and, unless `static` is False, the static origin. `files` stands for
    /var/lib/hams, whose published files nginx serves itself."""
    ban = _prod(origin_conf, "ban") + "/"
    text = readdress(origin_conf, (("/etc/nginx/hams/", ban), ("/var/log/nginx/access.log", access_log),
                                   ("127.0.0.1:8085", listen), ("127.0.0.1:8069", odoo), ("127.0.0.1:8072", gevent)))
    if files:
        text = text.replace("/var/lib/hams/", files.rstrip("/") + "/")
    static_conf = _prod(origin_conf, STATIC_CONF)
    if static and os.path.isfile(static_conf):
        text += readdress(static_conf, (("127.0.0.1:8085", listen), ("127.0.0.1:8767", DEAD),
                                        ("/var/log/nginx/access.log", access_log)))
    return text


# [@ANCHOR: front_end:tls_server]
def tls_server(origin_conf, listen, origin, cert, key, proxy_protocol=True):
    """apex-direct's TLS server in front of the origin layer. Without the router (`proxy_protocol` False) the client's
    address is the connection's own."""
    changes = [("listen 127.0.0.1:8446 ssl proxy_protocol;", "listen %s ssl%s;" % (listen, " proxy_protocol" if proxy_protocol else "")),
               ("/etc/letsencrypt/live/hams-apex/fullchain.pem", cert), ("/etc/letsencrypt/live/hams-apex/privkey.pem", key),
               ("127.0.0.1:8085", origin),
               # A test listens on a port other than 443, and Host must keep it or Odoo's redirects lose it.
               ("proxy_set_header Host $host;", "proxy_set_header Host $http_host;")]
    if not proxy_protocol:
        changes.append(("$proxy_protocol_addr", "$remote_addr"))
    return readdress(_prod(origin_conf, APEX_CONF), changes)


# [@ANCHOR: front_end:router]
def router(origin_conf, listen, apex):
    """The SNI router's stream block, listening on `listen` only."""
    ban = _prod(origin_conf, "ban") + "/"
    path = _prod(origin_conf, ROUTER_CONF)
    return readdress(path, (("/etc/nginx/hams/", ban), ("listen 66.135.10.56:443;", "listen %s;" % listen),
                            ("listen [2001:19f0:4000:3028::445]:443;", ""), ("127.0.0.1:443;", DEAD + ";"),
                            ("127.0.0.1:8443;", DEAD + ";"), ("127.0.0.1:8446;", apex + ";")))


# [@ANCHOR: front_end:main_config]
def main_config(directory, http, stream=""):
    """A main nginx file around the blocks, keeping every file it writes under `directory`."""
    temp = "".join("%s_temp_path %s/%s;\n" % (name, directory, name) for name in ("client_body", "proxy", "fastcgi", "uwsgi", "scgi"))
    load = "load_module %s;\n" % STREAM_MODULE if stream else ""
    return ("%sdaemon off;\npid %s/nginx.pid;\nerror_log stderr warn;\nevents {}\n%shttp {\ninclude /etc/nginx/mime.types;\naccess_log %s/access.log;\n%s%s}\n"
            % (load, directory, stream, directory, temp, http))


# [@ANCHOR: front_end:make_certificate]
def make_certificate(directory):
    """A certificate for the site's names, made for this run. Returns (certificate, key, SPKI hash for Chrome)."""
    cert, key = os.path.join(directory, "front.crt"), os.path.join(directory, "front.key")
    subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2", "-keyout", key, "-out", cert,
                    "-subj", "/CN=hams.com", "-addext", "subjectAltName=" + ",".join("DNS:" + name for name in NAMES)],
                   check=True, capture_output=True)
    public = subprocess.run(["openssl", "x509", "-in", cert, "-pubkey", "-noout"], check=True, capture_output=True).stdout
    der = subprocess.run(["openssl", "pkey", "-pubin", "-outform", "DER"], input=public, check=True, capture_output=True).stdout
    return cert, key, base64.b64encode(hashlib.sha256(der).digest()).decode()


# [@ANCHOR: front_end:test_proxy_template]
def test_proxy_template(origin_conf):
    """The nginx configuration that stands where socat does for the browser tests. zero_sudo/tests/common.py fills in
    @DIR@, @HTTPS@, @INNER@, @ODOO@, @CERT@ and @KEY@ for each test class (the test server is one threaded process, so
    the websocket goes to the same port as the rest)."""
    http = origin_servers(origin_conf, "@INNER@", "@ODOO@", "@ODOO@", "@DIR@/access.log", static=False)
    http += tls_server(origin_conf, "@HTTPS@", "@INNER@", "@CERT@", "@KEY@", proxy_protocol=False)
    return main_config("@DIR@", http)
