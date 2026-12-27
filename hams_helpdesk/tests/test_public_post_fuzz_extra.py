# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Every public POST route (webhooks, daemon pushes, form challenges), called with hostile bodies, never answers 500.

The GET twin is test_public_route_fuzz.py. Webhooks are POST-only, csrf off, and reachable by anyone, so the same rule
holds: a route that raises on a bad body is a server-exception ticket per probe, and one that reads a huge body into
memory or loops over it is unbounded work. The routes are read from the routing map of whatever modules are installed.
No request here carries a valid signature or key, so the answer must be a refusal (or a 2xx for routes that ignore what
they cannot verify) and never a 5xx; and each answer arrives promptly.
"""

import json
import logging
import time

import requests

from odoo.tests.common import tagged
from odoo.addons.zero_sudo.tests.common import HamsHttpCase
from odoo.addons.hams_helpdesk.tests.test_public_route_fuzz import SKIPPED_ROUTE_PREFIXES

_logger = logging.getLogger(__name__)

# A route that stores uploads or switches the user is not driven with junk.
_SKIPPED = dict(SKIPPED_ROUTE_PREFIXES, **{"/web/login": "login throttling would lock the test user out"})

# Each is (label, body bytes). Sizes stay small enough that a test run is fast and large enough to show unbounded work.
BODIES = (
    ("empty", b""),
    ("nul", b"\x00"),
    ("nul-in-json", b'{"a":"b\x00c","event_type":"\x00"}'),
    ("truncated-json", b'{"a":'),
    ("invalid-utf8", b"\xff\xfe\xfd{\x80}"),
    ("deep-array", b"[" * 200000),
    ("deep-object", b'{"a":' * 50000),
    ("json-null", b"null"),
    ("json-string", b'"x"'),
    ("json-array", b"[1,2,3]"),
    ("typed-wrong", json.dumps({"event_type": ["x"], "resource": "r", "action": 1, "alert": [], "domains": "d",
                                "api_identity": {"a": 1}, "id": [1], "type": {}, "Type": 5}).encode()),
    ("huge-ids", b'{"id": ' + b"9" * 4000 + b', "article_id": "' + b"9" * 4000 + b'", "ids": [1180591620717411303424], "uid": -1180591620717411303424}'),
    ("jsonrpc-junk", b'{"jsonrpc":"2.0","method":"call","params":[1,2,3],"id":{}}'),
    ("jsonrpc-null-params", b'{"jsonrpc":"2.0","method":"call","params":null}'),
    ("big-1mb", b'{"domains":["' + b"a" * (1 << 20) + b'"]}'),
    ("form-nul", b"a=%00&b=%FF&c[]=1&c[d]=2&kind=%00&token=%00"),
    ("multipart-bad", b"--x\r\nContent-Disposition: form-data; name=\x00\r\n\r\n"),
)
CONTENT_TYPES = (
    "application/json",
    "text/plain",
    "application/x-www-form-urlencoded",
    "multipart/form-data; boundary=x",
    "multipart/form-data",
    "application/xml",
    "application/json; charset=bogus-charset",
    "",
)
# What a webhook sender puts in its headers; all of it wrong.
HOSTILE_HEADERS = {
    "X-Hub-Signature-256": "sha256=" + "0" * 64,
    "X-GitHub-Event": "workflow_run",
    "X-GitHub-Delivery": "é" * 300,
    "Stripe-Signature": "t=0,v1=00",
    "Paypal-Transmission-Sig": "AAAA",
    "Paypal-Transmission-Id": "x" * 400,
    "Paypal-Cert-Url": "https://evil.example/cert.pem",
    "X-Amz-Sns-Message-Type": "Notification",
    "Authorization": "Bearer ÿ",
    "X-Api-Key": "0",
}
# A request slower than this to a refusal is unbounded work, not a slow machine.
_SLOW_SECONDS = 20


@tagged("post_install", "-at_install")
class TestPublicPostFuzzExtra(HamsHttpCase):
    def _public_post_routes(self):
        found = []
        for rule in self.env["ir.http"].routing_map().iter_rules():
            routing = rule.endpoint.routing
            if routing.get("type") not in ("http", "json", "jsonrpc") or routing.get("auth") not in ("public", "none"):
                continue
            if rule.methods is not None and "POST" not in rule.methods:
                continue
            if routing.get("csrf", True):
                continue  # a CSRF-protected route refuses a request without the token before its handler runs
            if any(rule.rule.startswith(prefix) for prefix in _SKIPPED):
                continue
            found.append(rule.rule)
        return sorted(set(found))

    def test_no_public_post_route_answers_5xx_to_a_hostile_body(self):
        routes = self._public_post_routes()
        self.assertGreater(len(routes), 5, "the routing map holds almost no public csrf-free POST routes")
        failures = {}
        sent = 0
        for pattern in routes:
            # A route's own <converter:id> parts get a hostile id; the rest of the path is as registered.
            path = pattern
            for token in ("<int:", "<string:", "<"):
                while token in path:
                    start = path.index(token)
                    end = path.index(">", start)
                    path = path[:start] + "9" * 40 + path[end + 1:]
            for label, body in BODIES:
                for content_type in CONTENT_TYPES:
                    headers = dict(HOSTILE_HEADERS)
                    if content_type:
                        headers["Content-Type"] = content_type
                    sent += 1
                    started = time.monotonic()
                    for _ in (1, 2):
                        try:
                            response = self.url_open(path, data=body, headers=headers, method="POST", allow_redirects=False, timeout=60)
                            status = response.status_code
                            retry = response.headers.get("Retry-After")
                            break
                        except requests.RequestException as error:
                            # A routing 404 answers before it reads the body, so on a loaded box the client can lose
                            # the connection mid-answer (round 270: one ChunkedEncodingError in 9112 requests, the
                            # server had logged a 404). A route that fails to answer fails again on a fresh
                            # connection; only a repeat counts.
                            status, retry = type(error).__name__, None
                    took = time.monotonic() - started
                    if took > _SLOW_SECONDS:
                        failures.setdefault(pattern, []).append((label, content_type, "took %.0fs" % took))
                    elif isinstance(status, str) or (status >= 500 and not (status == 503 and retry)):
                        failures.setdefault(pattern, []).append((label, content_type, status))
        _logger.info("public post fuzz: %d routes, %d requests, failures on %s", len(routes), sent, sorted(failures))
        self.assertFalse(
            failures,
            "public POST routes that answered 5xx, did not answer, or were slow:\n"
            + "\n".join(f"{p}  e.g. {a[0]}  ({len(a)} requests)" for p, a in failures.items()),
        )
