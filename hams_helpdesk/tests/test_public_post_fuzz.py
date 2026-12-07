# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Every public POST and JSON route, called with hostile bodies, never raises and never writes.

The sibling of test_public_route_fuzz.py for the routes that take a body: forms, JSON-RPC and webhooks. Routes are read
from the routing map of whatever modules are installed. Each is sent wrong types, huge strings, NUL bytes, lone
surrogates, overflowing and negative numbers, missing and repeated fields, a bad and a good CSRF token. A 5xx, an
unhandled exception in a JSON-RPC error, or a new user or partner row is a defect.
"""

import inspect
import json
import logging
import re
from urllib.parse import quote

import requests
import werkzeug.exceptions

import odoo.exceptions
from odoo.tests.common import tagged
from odoo.addons.zero_sudo.tests.common import HamsHttpCase

_logger = logging.getLogger(__name__)

SKIPPED_ROUTE_PREFIXES = {
    "/websocket": "a WebSocket upgrade, not a page",
    "/longpolling": "a held-open poll",
    "/bus/": "bus long poll, held open",
    "/web/database/": "database manager",
    "/web/session/logout": "ends the session the test runs on",
    "/web/session/destroy": "ends the session the test runs on",
    "/web/become": "switches the session user",  # burn-ignore: a route prefix the fuzz skips, never a URL we redirect to
    "/report/": "renders PDFs by starting wkhtmltopdf",
    "/odoo/upgrade_modules": "module installer",
    "/web/binary/upload": "stores a file",  # burn-ignore: a route prefix the fuzz skips, never a URL we redirect to
}

_DELIBERATE_TYPES = (odoo.exceptions.UserError, odoo.exceptions.AccessError, odoo.exceptions.AccessDenied, werkzeug.exceptions.HTTPException)

# Exception classes Odoo raises on purpose and turns into a JSON-RPC error answer.
_DELIBERATE = ("odoo.exceptions.", "werkzeug.exceptions.")

BAD_VALUES = (
    None,
    True,
    -1,
    0,
    10**30,
    -(10**30),
    1.5e308,
    "",
    "x" * 20_000,
    "a\x00b",
    "\ud800",
    "‮\U0001f600Ω\u0000",
    "9" * 40,
    "-1",
    "1e999",
    "' OR 1=1--",
    [],
    [1, "a", None, [[]]],
    {},
    {"a": {"b": {"c": [1]}}},
)

COMMON_NAMES = (
    "name", "email", "login", "password", "callsign", "message", "body", "subject", "reason", "url", "token", "id",
    "ids", "page", "limit", "offset", "lat", "lon", "latitude", "longitude", "grid", "freq", "frequency", "date",
    "category", "type", "text", "comment", "details", "post_id", "node_id", "key", "signature", "payload", "data",
)

_PLACEHOLDER = re.compile(r"<(?:[^:>]+(?:\([^)]*\))?:)?[^>]+>")
_CSRF = re.compile(r'name="csrf_token"\s+value="([^"]+)"')


def _concrete(pattern, token):
    return _PLACEHOLDER.sub(quote(token, safe=""), pattern)


def _text(value):
    return value if isinstance(value, str) else json.dumps(value)


def _form(fields):
    """A urlencoded body built by hand: requests refuses to encode a lone surrogate, a server must still survive one."""
    body = "&".join(
        quote(k, safe="", errors="surrogatepass") + "=" + quote(v, safe="", errors="surrogatepass") for k, v in fields.items()
    )
    return {"data": body, "headers": {"Content-Type": "application/x-www-form-urlencoded"}}


class _ServerErrors(logging.Handler):
    """Collects what Odoo logs for a request that raised, whatever the route answers to the client."""

    def __init__(self):
        super().__init__(level=logging.ERROR)
        self.seen = []

    def emit(self, record):
        if record.name == "odoo.http" and record.getMessage().startswith("Exception during request handling"):
            self.seen.append(record.exc_info[1] if record.exc_info else None)


@tagged("post_install", "-at_install")
class TestPublicPostFuzz(HamsHttpCase):
    def _post_routes(self):
        """(pattern, kind, csrf, handler-parameter-names) for each public route taking a body."""
        found = {}
        for rule in self.env["ir.http"].routing_map().iter_rules():
            routing = rule.endpoint.routing
            kind = routing.get("type")
            if kind not in ("http", "json", "jsonrpc") or routing.get("auth") not in ("public", "none"):
                continue
            if kind == "http" and (rule.methods is None or "POST" not in rule.methods):
                continue
            if any(rule.rule.startswith(prefix) for prefix in SKIPPED_ROUTE_PREFIXES):
                continue
            # Only routes this project wrote (or overrides): Odoo's own routes are Odoo's to fix.
            try:
                source = inspect.getsourcefile(rule.endpoint.original_endpoint) or ""
            except (AttributeError, TypeError):
                source = ""
            if "/hams_com/" not in source and "/hams_open/" not in source:
                continue
            try:
                names = tuple(list(inspect.signature(rule.endpoint.original_endpoint).parameters)[1:])
            except (TypeError, ValueError):
                names = ()
            names = tuple(n for n in names if n not in ("kw", "kwargs", "post", "args"))
            found[rule.rule] = ("http" if kind == "http" else "json", routing.get("csrf", True), names)
        return sorted((pattern, *rest) for pattern, rest in found.items())

    def _fields(self, names):
        pool = tuple(dict.fromkeys(names + COMMON_NAMES))
        for value in BAD_VALUES:
            yield {name: value for name in pool}
        # One field at a time, to reach per-field validation behind an earlier one.
        for name in names[:6]:
            for value in BAD_VALUES[::2]:
                yield {name: value}
        yield {}

    def _bodies(self, kind, names, csrf_token):
        """(label, kwargs-for-url_open) pairs."""
        for fields in self._fields(names):
            if kind == "json":
                # params itself is always an object: Odoo core's dispatcher rejects any other shape before a route runs.
                yield "rpc", {
                    "data": json.dumps({"jsonrpc": "2.0", "method": "call", "id": 1, "params": fields}, allow_nan=True),
                    "headers": {"Content-Type": "application/json"},
                }
            else:
                form = {k: _text(v) for k, v in fields.items()}
                yield "form-badcsrf", _form(dict(form, csrf_token="bad"))
                yield "form-nocsrf", _form(form)
                yield "form-csrf", _form(dict(form, csrf_token=csrf_token))
                yield "json-csrf", {
                    "data": json.dumps(dict(fields, csrf_token=csrf_token)),
                    "headers": {"Content-Type": "application/json"},
                }
        for raw in ("", "[", "null", "[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]", '{"a":NaN}', b"\xff\xfe\x00"):
            for ctype in ("application/json", "application/x-www-form-urlencoded", "text/plain", "multipart/form-data; boundary=x"):
                yield "raw", {"data": raw, "headers": {"Content-Type": ctype}}

    def _row_counts(self):
        self.env.cr.execute("SELECT (SELECT count(*) FROM res_users), (SELECT count(*) FROM res_partner)")
        return self.env.cr.fetchone()

    def _json_defect(self, response):
        try:
            body = response.json()
        except ValueError:
            return None
        error = body.get("error") if isinstance(body, dict) else None
        if not isinstance(error, dict):
            return None
        name = (error.get("data") or {}).get("name", "")
        if name and not name.startswith(_DELIBERATE):
            return name
        return None

    def test_no_public_post_route_raises_or_writes_on_bad_input(self):
        routes = self._post_routes()
        self.assertGreater(len(routes), 5, "the routing map holds almost no public POST routes")
        login = self.url_open("/web/login")
        match = _CSRF.search(login.text)
        csrf_token = match.group(1) if match else ""
        before = self._row_counts()
        failures = {}
        sent = 0
        errors = _ServerErrors()
        logging.getLogger("odoo.http").addHandler(errors)
        self.addCleanup(logging.getLogger("odoo.http").removeHandler, errors)
        for pattern, kind, _csrf, names in routes:
            path = _concrete(pattern, "1")
            for label, kwargs in self._bodies(kind, names, csrf_token):
                sent += 1
                errors.seen.clear()
                try:
                    response = self.url_open(path, allow_redirects=False, timeout=30, **kwargs)
                except requests.RequestException as error:
                    failures.setdefault(pattern, []).append((label, type(error).__name__))
                    continue
                status = response.status_code
                if errors.seen and not all(isinstance(e, _DELIBERATE_TYPES) for e in errors.seen):
                    failures.setdefault(pattern, []).append((label, type(errors.seen[0]).__name__))
                    continue
                if status == 503 and response.headers.get("Retry-After"):
                    continue
                if status >= 500:
                    failures.setdefault(pattern, []).append((label, status))
                    continue
                defect = self._json_defect(response)
                if defect:
                    failures.setdefault(pattern, []).append((label, defect))
                    _logger.info("FUZZDEFECT %s %s %s", pattern, label, defect)
        after = self._row_counts()
        _logger.info("public post fuzz: %d routes, %d requests, %d failing: %s", len(routes), sent, len(failures), sorted(failures))
        self.assertFalse(
            failures,
            "public POST/JSON routes that raised on bad input:\n"
            + "\n".join(f"{p}  e.g. {a[0]}  ({len(a)} requests)" for p, a in failures.items()),
        )
        self.assertEqual(before, after, "a hostile request created a user or partner")
