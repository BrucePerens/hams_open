#!/usr/bin/env python3
# Copyright © Bruce Perens K6BP. AGPL-3.0.
"""test.py --prefork: serve the database the tests just installed with Odoo's prefork server, as hams1 does.

The ordinary test run is one threaded process (--workers=0) with no cron and no limits. This stage starts the server with
HTTP workers, the evented websocket process, two cron threads, the provisioned per-worker limits, proxy_mode and no database
list, then checks what only several processes can get wrong: a session made in one worker and used in
others, a cached system parameter changed in one worker and read in all, a bus message from an HTTP worker reaching a
websocket in the evented process, and a new cron job run by a cron worker. Any ERROR, CRITICAL, traceback or limit
message in the server's log fails the stage.

When the addons path holds hams_com, all of that goes through nginx running the deployed hams-tunnel-origin.conf (the
tunnel's own origin layer), so Odoo sees the headers production's proxy sends. The same nginx also runs the static
origin, the TLS server and the SNI router (front_end.py), and one check goes through that whole chain as a browser on
port 443 would, as does the websocket check. The relay and package files nginx serves from disk are written to a stand-in for
/var/lib/hams and fetched. Firefox stays on the origin layer.
"""
import concurrent.futures
import http.client
import json
import os
import re
import shutil
import signal
import socket
import ssl
import subprocess
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request

import firefox_smoke
import front_end
from infrastructure import ODOO_CONF_GEVENT_MEMORY_LIMITS, ODOO_CONF_WORKER_LIMITS


# [@ANCHOR: prefork_stage:check_firefox]
def check_firefox(base_url):
    """The second engine: every public page that answers 200 here, then the signed-in web client (firefox_smoke.py)."""
    paths = [path for path in firefox_smoke.PUBLIC_PATHS if status_and_headers(base_url + path)[0] == 200]
    firefox_smoke.check(base_url, paths, login=("admin", "admin"))


# Two HTTP workers are the smallest number that has a second process to disagree with the first (hams1 has 25).
WORKERS = 2
SERVER_WIDE = "base,rpc,web"
GUARD_MODULE = "hams_rpc_guard"
BAD_LOG = re.compile(
    r" (?:ERROR|CRITICAL) |^Traceback \(most recent call last\)|time limit \(\d+/\d+s?\) reached"
    r"|virtual real time limit|memory limit \(\d+\) reached|memory limit reached| timeout after \d+s"
)
# What a test instance cannot do: it has no network and none of the host's provisioned secrets. Matched against the first
# line of a log record, so the traceback under it goes with it. Add an entry only with the reason it cannot work here.
NO_NETWORK_OR_SECRETS = (
    r"Job 'Edge Routing: Sync domains to PagerDuty' .* failed",  # no PagerDuty API identity is configured
    r"news search: both searches failed",  # no network
    r"news feeds: every one of the \d+ feeds failed",  # no network
    r"Public key list: the inventory cannot be read.*relay_issuer_public\.hex",  # key file made by provisioning
)
# Two requests wrote one row at once (a second browser's web client does): Odoo logs the statement at ERROR and runs the
# request again. When the retries run out, the request's own error is logged too, and that still fails the stage.
RETRIED = ("odoo.sql_db: bad query:", "could not serialize access due to concurrent update")
RECORD_START = re.compile(r"^\d{4}-\d\d-\d\d \d\d:\d\d:\d\d,\d+ ", re.MULTILINE)


ORIGIN_CONF = os.path.join("nginx", "prod", "hams-tunnel-origin.conf")
CSP_MODULE = "content_security_policy"


def find_origin_conf(addons_path):
    """The deployed nginx configuration, from whichever addons directory is the hams_com tree; None without one."""
    for directory in addons_path.split(","):
        path = os.path.join(directory, ORIGIN_CONF)
        if os.path.isfile(path):
            return path
    return None


def nginx_config(origin_conf, directory, listen, http_port, gevent_port, sni=None):
    """Write the deployed configuration, re-addressed to this run, and a main file around it; return the main file.
    With `sni` (a port), the SNI router listens there, in front of the TLS server, in front of the origin layer."""
    origin_text = front_end.origin_servers(origin_conf, "127.0.0.1:%d" % listen, "127.0.0.1:%d" % http_port,
                                           "127.0.0.1:%d" % gevent_port, os.path.join(directory, "access.log"),
                                           static=sni is not None, files=os.path.join(directory, "files"))
    stream = ""
    if sni is not None:
        cert, key, _spki = front_end.make_certificate(directory)
        apex = "127.0.0.1:%d" % free_port()
        origin_text += front_end.tls_server(origin_conf, apex, "127.0.0.1:%d" % listen, cert, key)
        stream = front_end.router(origin_conf, "127.0.0.1:%d" % sni, apex)
    origin = os.path.join(directory, "origin.conf")
    with open(origin, "w", encoding="utf-8") as handle:
        handle.write(origin_text)
    for name in ("client_body", "proxy", "fastcgi", "uwsgi", "scgi"):
        os.mkdir(os.path.join(directory, name))
    main = os.path.join(directory, "nginx.conf")
    with open(main, "w", encoding="utf-8") as handle:
        handle.write(front_end.main_config(directory, "include %s;\n" % origin, stream))
    return main


# (URL, file under /var/lib/hams, Content-Type, part of Cache-Control) for what nginx serves from disk without Odoo.
PUBLISHED_FILES = (
    ("/relay/callbook/v1/manifest.json", "callbook_releases/v1/manifest.json", "application/json", "max-age=300"),
    ("/relay/manuals/v1/files/prefork.0123abcd.html", "relay_manuals/v1/files/prefork.0123abcd.html",
     "application/octet-stream", "no-transform"),
    ("/relay/satellites/v1/manifest.json", "relay_satellites/v1/manifest.json", "application/json", "max-age=300"),
    ("/packages/index.json", "packages/index.json", "application/json", "max-age=60"),
    ("/wrt.sh", "packages/wrt.sh", "text/plain", "max-age=60"),
)


# [@ANCHOR: prefork_stage:check_published_files]
def check_published_files(base_url, files):
    """The relay and package files the deployed configuration serves from disk: write one of each under `files` (which
    stands for /var/lib/hams) and fetch it. An X-Accel file is not reachable by name."""
    for url, name, content_type, cache in PUBLISHED_FILES:
        path = os.path.join(files, name)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w", encoding="utf-8") as handle:
            handle.write(name)
        status, headers = status_and_headers(base_url + url)
        got = (status, headers.get("Content-Type"), headers.get("Content-Length"), headers.get("Set-Cookie"))
        if got != (200, content_type, str(len(name)), None) or cache not in headers.get("Cache-Control", ""):
            raise RuntimeError("%s answered %r, Cache-Control %r" % (url, got, headers.get("Cache-Control")))
    status, _headers = status_and_headers(base_url + "/_relay_files/" + "0" * 64)
    if status != 404:
        raise RuntimeError("the internal relay file path answered %d to a client" % status)


# [@ANCHOR: prefork_stage:tls_request]
def tls_request(port, name, path, certificate, headers=None):
    """One GET through the TLS chain, as a browser asking for `name` would send it (SNI and Host), verifying the run's
    certificate. Returns (status, headers)."""
    context = ssl.create_default_context(cafile=certificate)
    with socket.create_connection(("127.0.0.1", port), 60) as plain, context.wrap_socket(plain, server_hostname=name) as link:
        lines = ["GET %s HTTP/1.1" % path, "Host: %s" % name, "Connection: close"]
        lines += ["%s: %s" % item for item in (headers or {}).items()]
        link.sendall(("\r\n".join(lines) + "\r\n\r\n").encode())
        reply = http.client.HTTPResponse(link)
        reply.begin()
        reply.read()
        return reply.status, reply.headers


# [@ANCHOR: prefork_stage:check_tls_chain]
def check_tls_chain(port, certificate, csp_installed):
    """SNI router, TLS server, origin layer and static origin, as one chain in front of the running Odoo."""
    status, headers = tls_request(port, "hams.com", "/web/health", certificate)
    if status != 200 or not headers.get("Strict-Transport-Security"):
        raise RuntimeError("hams.com/web/health answered %d through the router" % status)
    if csp_installed:
        status, headers = tls_request(port, "hams.com", "/contactus", certificate)
        if not headers.get("Content-Security-Policy"):
            raise RuntimeError("no Content-Security-Policy on hams.com through the router (status %d)" % status)
    status, headers = tls_request(port, "static.hams.com", "/web/static/img/favicon.ico", certificate)
    if status != 200 or headers.get("Access-Control-Allow-Origin") != "*" or headers.get("Set-Cookie"):
        raise RuntimeError("the static origin answered %d, Access-Control-Allow-Origin %r" %
                           (status, headers.get("Access-Control-Allow-Origin")))
    status, _headers = tls_request(port, "static.hams.com", "/web/login", certificate)
    if status != 404:
        raise RuntimeError("the static origin served /web/login (%d)" % status)


class _NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args):
        return None


def status_and_headers(url, headers=None):
    opener = urllib.request.build_opener(_NoRedirect)
    try:
        with opener.open(urllib.request.Request(url, headers=headers or {}), timeout=60) as reply:
            return reply.status, reply.headers
    except urllib.error.HTTPError as e:
        return e.code, e.headers


def check_front_end(base_url, csp_installed):
    # /web/login may redirect (303); the headers that matter are those of the page a browser ends on.
    path = "/web/login"
    for _hop in range(5):
        status, headers = status_and_headers(base_url + path)
        if status not in (301, 302, 303, 307, 308):
            break
        target = urllib.parse.urlsplit(headers.get("Location", ""))
        path = target.path + ("?" + target.query if target.query else "")
    wanted = ["Strict-Transport-Security"] + (["Content-Security-Policy"] if csp_installed else [])
    missing = [name for name in wanted if not headers.get(name)]
    if status != 200 or missing:
        raise RuntimeError("%s answered %d, without %s" % (path, status, ", ".join(missing) or "nothing missing"))
    status, headers = status_and_headers(base_url + "/web/login", {"X-Forwarded-Proto": "http"})
    if status != 301 or not headers.get("Location", "").startswith("https://"):
        raise RuntimeError("a plain-http request answered %d, not a redirect to https" % status)
    status, _headers = status_and_headers(base_url + "/web/database/manager")
    if status != 404:
        raise RuntimeError("/web/database/manager answered %d" % status)


def free_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def server_command(odoo_bin, addons_path, db, http_port, gevent_port):
    guard = any(os.path.isdir(os.path.join(d, GUARD_MODULE)) for d in addons_path.split(","))
    cmd = [
        odoo_bin,
        "--load=" + SERVER_WIDE + ("," + GUARD_MODULE if guard else ""),
        "--addons-path", addons_path,
        "-d", db,
        # No --db-filter, unlike hams1: with one, Odoo lists only databases the connecting role owns, and a test database is
        # owned by the test role, so every anonymous page would redirect to the database selector. -d alone names it.
        "--no-database-list",
        "--proxy-mode",
        "--workers", str(WORKERS),
        "--http-interface", "127.0.0.1",
        "--http-port", str(http_port),
        "--gevent-port", str(gevent_port),
    ]
    for key, value in ODOO_CONF_WORKER_LIMITS + ODOO_CONF_GEVENT_MEMORY_LIMITS:
        cmd += ["--" + key.replace("_", "-"), str(value)]
    return cmd


# [@ANCHOR: prefork_stage:bad_log_lines]
def bad_log_lines(text):
    """The offending line of every log record that shows an error or a limit, but for NO_NETWORK_OR_SECRETS."""
    starts = [0] + [m.start() for m in RECORD_START.finditer(text)] + [len(text)]
    bad = []
    for begin, end in zip(starts, starts[1:]):
        lines = text[begin:end].splitlines()
        if not lines or any(re.search(pattern, lines[0]) for pattern in NO_NETWORK_OR_SECRETS):
            continue
        if lines and RETRIED[0] in lines[0] and RETRIED[1] in text[begin:end]:
            continue
        bad += [line for line in lines if BAD_LOG.search(line)][:1]
    return bad


class Client:
    """A JSON-RPC session over HTTP, with one cookie that any worker must accept."""

    def __init__(self, base_url):
        self.base_url = base_url
        self.cookie = None

    def request(self, path, params=None, timeout=60):
        headers = {"Cookie": self.cookie} if self.cookie else {}
        data = None
        if params is not None:
            data = json.dumps({"jsonrpc": "2.0", "method": "call", "params": params}).encode()
            headers["Content-Type"] = "application/json"
        with urllib.request.urlopen(urllib.request.Request(self.base_url + path, data, headers), timeout=timeout) as reply:
            session = re.search(r"session_id=[^;]+", ", ".join(reply.headers.get_all("Set-Cookie") or []))
            if session:
                self.cookie = session.group(0)
            body = reply.read()
        if params is None:
            return body
        answer = json.loads(body)
        if "error" in answer:
            raise RuntimeError("%s: %s" % (path, answer["error"].get("data", {}).get("message") or answer["error"]))
        return answer.get("result")

    def call(self, model, method, *args, **kwargs):
        return self.request(
            "/web/dataset/call_kw/%s/%s" % (model, method),
            {"model": model, "method": method, "args": list(args), "kwargs": kwargs},
        )


def wait_for(what, probe, timeout, interval=1.0):
    deadline = time.monotonic() + timeout
    last = None
    while time.monotonic() < deadline:
        try:
            value = probe()
            if value:
                return value
        except OSError as e:
            last = e
        time.sleep(interval)
    raise RuntimeError("%s: nothing after %ds%s" % (what, timeout, " (%s)" % last if last else ""))


def check_cache_signalling(client):
    key = "hams_test.prefork_value"

    def read_everywhere():
        with concurrent.futures.ThreadPoolExecutor(max_workers=4 * WORKERS) as pool:
            return set(pool.map(lambda _i: client.call("ir.config_parameter", "get_param", key), range(10 * WORKERS)))

    for value in ("first", "second"):
        client.call("ir.config_parameter", "set_param", key, value)
        seen = read_everywhere()
        if seen != {value}:
            raise RuntimeError("system parameter set to %r, workers answered %r" % (value, seen))


# [@ANCHOR: prefork_stage:open_websocket]
def open_websocket(port, cookie, certificate=None):
    """A websocket on 127.0.0.1:port; with `certificate`, as a browser on hams.com opens it through the TLS chain."""
    import websocket  # python3-websocket, an Odoo dependency

    if not certificate:
        return websocket.create_connection("ws://127.0.0.1:%d/websocket" % port, cookie=cookie, timeout=30)
    context = ssl.create_default_context(cafile=certificate)
    link = context.wrap_socket(socket.create_connection(("127.0.0.1", port), 30), server_hostname="hams.com")
    return websocket.create_connection("wss://hams.com/websocket", cookie=cookie, socket=link, timeout=30)


def check_websocket(client, port, certificate=None):
    channel = client.call("discuss.channel", "create", [{"name": "prefork stage", "channel_type": "channel"}])[0]
    link = open_websocket(port, client.cookie, certificate)
    try:
        link.send(json.dumps({"event_name": "subscribe",
                              "data": {"channels": ["discuss.channel_%d" % channel], "last": 0}}))
        time.sleep(2)  # the subscription is not acknowledged
        client.call("discuss.channel", "message_post", channel, body="prefork-marker", message_type="comment")
        deadline = time.monotonic() + 30
        while time.monotonic() < deadline:
            if "prefork-marker" in link.recv():
                return
        raise RuntimeError("the message posted through an HTTP worker did not arrive")
    finally:
        link.close()


def check_cron(client):
    key = "hams_test.prefork_cron"
    model_id = client.call("ir.model", "search", [("model", "=", "ir.config_parameter")])[0]
    client.call("ir.cron", "create", [{
        "name": "prefork stage", "model_id": model_id, "state": "code",
        "code": "env['ir.config_parameter'].set_param(%r, 'ran')" % key,
        "interval_number": 1, "interval_type": "days",
    }])
    # A cron worker wakes every 60 s and runs whatever else the install left due first.
    wait_for("cron job run by a cron worker", lambda: client.call("ir.config_parameter", "get_param", key) == "ran", 300, 5)


def run(odoo_bin, addons_path, db, log_path, say=print, launch=None):
    """Return the list of problems; empty when the stage passes. `launch(command, log_path)`, when given, starts the
    server in place of a child process and returns the function that stops it and returns any problems it found."""
    http_port, gevent_port = free_port(), free_port()
    problems = []
    command = server_command(odoo_bin, addons_path, db, http_port, gevent_port)
    server, stop = None, None
    if launch:
        stop = launch(command, log_path)
    else:
        with open(log_path, "wb") as log:
            server = subprocess.Popen(command, stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
    nginx, nginx_dir = None, None
    try:
        client = Client("http://127.0.0.1:%d" % http_port)
        wait_for("HTTP worker", lambda: client.request("/web/health"), 180)
        wait_for("evented process", lambda: socket.create_connection(("127.0.0.1", gevent_port), 1), 60)
        websocket_port = gevent_port
        origin_conf = find_origin_conf(addons_path)
        if origin_conf:
            listen, sni = free_port(), free_port()
            if not os.path.exists(front_end.STREAM_MODULE):
                say("[*] prefork: libnginx-mod-stream is not installed; no SNI router, TLS or static origin check")
                sni = None
            nginx_dir = tempfile.mkdtemp(prefix="prefork_nginx_")
            main = nginx_config(origin_conf, nginx_dir, listen, http_port, gevent_port, sni)
            with open(log_path + ".nginx", "wb") as log:
                nginx = subprocess.Popen([shutil.which("nginx") or "/usr/sbin/nginx", "-c", main, "-p", nginx_dir],
                                         stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
            wait_for("nginx", lambda: socket.create_connection(("127.0.0.1", listen), 1), 30)
            client = Client("http://127.0.0.1:%d" % listen)
            websocket_port = listen
        else:
            say("[*] prefork: no %s on the addons path; checking Odoo without a front end" % ORIGIN_CONF)
        client.request("/web/session/authenticate", {"db": db, "login": "admin", "password": "admin"})
        has_discuss = client.call("ir.model", "search_count", [("model", "=", "discuss.channel")])
        checks = [("cache signalling between workers", lambda: check_cache_signalling(client))]
        if origin_conf:
            csp = client.call("ir.module.module", "search_count",
                              [("name", "=", CSP_MODULE), ("state", "=", "installed")])
            checks.append(("deployed nginx configuration", lambda: check_front_end(client.base_url, csp)))
            certificate = os.path.join(nginx_dir, "front.crt")
            if sni is not None:
                checks.append(("SNI router, TLS and static origin", lambda: check_tls_chain(sni, certificate, csp)))
            files = os.path.join(nginx_dir, "files")
            checks.append(("files nginx serves from disk", lambda: check_published_files(client.base_url, files)))
        if has_discuss:
            chain = (sni, os.path.join(nginx_dir, "front.crt")) if origin_conf and sni is not None else (websocket_port, None)
            checks.append(("bus message to a websocket", lambda: check_websocket(client, *chain)))
        if firefox_smoke.find_firefox():
            checks.append(("Firefox smoke run", lambda: check_firefox(client.base_url)))
        else:
            say("[*] prefork: firefox-esr is not installed; no second-browser check")
        checks.append(("cron worker", lambda: check_cron(client)))
        for name, check in checks:
            try:
                check()
                say("[*] prefork: %s ok" % name)
            except Exception as e:  # audit-ignore-catch-all: every check is reported
                problems.append("%s: %s" % (name, e))
    except Exception as e:  # audit-ignore-catch-all: reported as the stage's failure
        problems.append(str(e))
    finally:
        if nginx is not None:
            nginx.terminate()
            nginx.wait(timeout=30)
        if nginx_dir:
            shutil.rmtree(nginx_dir, ignore_errors=True)
        if stop:
            problems += stop()
        else:
            server.send_signal(signal.SIGINT)  # the master only: it stops its workers itself
            try:
                server.wait(timeout=90)
            except subprocess.TimeoutExpired:
                problems.append("the server did not stop within 90 s of SIGINT")
                os.killpg(server.pid, signal.SIGKILL)
                server.wait()
    with open(log_path, encoding="utf-8", errors="replace") as log:
        problems += ["server log: " + line for line in bad_log_lines(log.read())[:40]]
    return problems
