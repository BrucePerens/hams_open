# Copyright © Bruce Perens K6BP. AGPL-3.0-or-later.
"""deploy/ham_station_enrol.py against a stub hams.com on localhost: key made 0600, files written, a refusal leaves no key."""

import http.server
import json
import os
import stat
import subprocess
import sys
import threading

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPT = os.path.join(HERE, "..", "deploy", "ham_station_enrol.py")


def serve(enrol_result):
    seen = []

    class Handler(http.server.BaseHTTPRequestHandler):
        def do_POST(self):
            body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            seen.append((self.path, body["params"]))
            result = {"uid": 7} if self.path == "/web/session/authenticate" else enrol_result
            data = json.dumps({"jsonrpc": "2.0", "id": None, "result": result}).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def log_message(self, *a):
            pass

    server = http.server.HTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server, seen


def run(server, out):
    env = dict(os.environ, HAMS_PASSWORD="pw")
    return subprocess.run(
        [sys.executable, SCRIPT, "--server", f"http://127.0.0.1:{server.server_port}", "--login", "k6bp",
         "--out-dir", str(out)], capture_output=True, text=True, env=env)


# Tests [@ANCHOR: ham_proxy_station_enrol_rpc]
# Tests [@ANCHOR: ham_proxy_station_enrol_key_and_csr]
# Tests [@ANCHOR: ham_proxy_station_enrol_main]
def test_enrol_writes_key_chain_and_ca_and_sends_only_a_request(tmp_path):
    server, seen = serve({"status": "success", "chain_pem": "LEAF\nCA\n", "ca_pem": "CA\n", "serial": "ab",
                          "not_after": "2028-01-01"})
    r = run(server, tmp_path)
    server.shutdown()
    assert r.returncode == 0, r.stderr
    assert (tmp_path / "station.pem").read_text() == "LEAF\nCA\n" and (tmp_path / "ca.pem").read_text() == "CA\n"
    assert stat.S_IMODE(os.stat(tmp_path / "station.key").st_mode) == 0o600
    assert "BEGIN EC PRIVATE KEY" in (tmp_path / "station.key").read_text()
    enrol = [p for path, p in seen if path == "/station-cert/enrol"][0]
    assert list(enrol) == ["csr_pem"] and "CERTIFICATE REQUEST" in enrol["csr_pem"] and "PRIVATE" not in enrol["csr_pem"]
    again = run(server, tmp_path)
    assert again.returncode != 0 and "exists" in again.stderr


def test_a_refusal_writes_no_files(tmp_path):
    server, _ = serve({"status": "refused", "reason": "no_licensed_callsign"})
    r = run(server, tmp_path)
    server.shutdown()
    assert r.returncode != 0 and "no_licensed_callsign" in r.stderr
    assert os.listdir(tmp_path) == []
