#!/usr/bin/env python3
# Copyright © Bruce Perens K6BP. AGPL-3.0-or-later.
"""Get a station certificate for a hams-node or a site gateway from hams.com (web-over-rf-gateway.md section 4).

Run it on the gateway host (or on a PC, then copy the three files to the node). It makes a P-256 key with `openssl`, signs in as the
station owner (a Verified Ham: the certificate carries that member's own callsign), posts the certificate request to
`/station-cert/enrol` and writes, under --out-dir:

  station.key   the private key (mode 0600; it never leaves this machine except by your own copy)
  station.pem   the station certificate chain      -> gateway `--cert`, hams-node `node_cert`
  ca.pem        the issuing CA chain               -> gateway `--client-ca`, hams-node `gateway_ca` (and `--upstream-ca`)

The key is `station.key` for the gateway's `--key` and the node's `node_key`. The password comes from HAMS_PASSWORD or a prompt.
"""

import argparse
import getpass
import http.cookiejar
import json
import os
import subprocess
import sys
import urllib.request


# [@ANCHOR: ham_proxy_station_enrol_rpc]
def rpc(opener, url, params):
    body = json.dumps({"jsonrpc": "2.0", "method": "call", "params": params}).encode()
    request = urllib.request.Request(url, body, {"Content-Type": "application/json"})
    with opener.open(request, timeout=60) as response:
        answer = json.load(response)
    if "error" in answer:
        raise SystemExit("hams.com refused the request: " + str(answer["error"].get("data", {}).get("message", answer["error"]))[:300])
    return answer["result"]


# [@ANCHOR: ham_proxy_station_enrol_key_and_csr]
def make_key_and_csr(key_path):
    """Writes a new P-256 key (0600) and returns its PEM certificate request; the CA ignores the request's subject."""
    fd = os.open(key_path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    os.close(fd)
    subprocess.run(["openssl", "ecparam", "-genkey", "-name", "prime256v1", "-noout", "-out", key_path], check=True)
    csr = subprocess.run(["openssl", "req", "-new", "-key", key_path, "-subj", "/CN=station"], check=True,
                         capture_output=True, text=True)
    return csr.stdout


# [@ANCHOR: ham_proxy_station_enrol_main]
def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--server", default="https://hams.com")
    ap.add_argument("--login", required=True, help="your hams.com login")
    ap.add_argument("--db", default="", help="database name, only if the server needs it")
    ap.add_argument("--out-dir", default=".")
    args = ap.parse_args(argv)
    out = os.path.abspath(args.out_dir)
    os.makedirs(out, exist_ok=True)
    paths = {name: os.path.join(out, name) for name in ("station.key", "station.pem", "ca.pem")}
    for path in paths.values():
        if os.path.exists(path):
            raise SystemExit(f"{path} exists; move it away first (a new key means new files)")
    password = os.environ.get("HAMS_PASSWORD") or getpass.getpass("hams.com password: ")
    opener = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))
    base = args.server.rstrip("/")
    csr = make_key_and_csr(paths["station.key"])
    try:
        rpc(opener, base + "/web/session/authenticate", {"db": args.db, "login": args.login, "password": password})
        result = rpc(opener, base + "/station-cert/enrol", {"csr_pem": csr})
        if result.get("status") != "success":
            raise SystemExit("no certificate: " + json.dumps(result)[:300])
    except BaseException:
        os.remove(paths["station.key"])
        raise
    for name, text in (("station.pem", result["chain_pem"]), ("ca.pem", result["ca_pem"])):
        with open(paths[name], "w", encoding="ascii") as f:
            f.write(text)
    print(f"station certificate {result['serial']} valid until {result['not_after']}; files in {out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
