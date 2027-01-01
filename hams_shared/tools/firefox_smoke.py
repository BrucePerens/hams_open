#!/usr/bin/env python3
# Copyright © Bruce Perens K6BP. AGPL-3.0.
"""A second browser engine for the prefork stage: load the main pages in headless Firefox and fail on a script error.

Tours and browser tests run in Chromium only, and members also use Firefox. Firefox is driven over WebDriver BiDi, which it
speaks itself on --remote-debugging-port: no geckodriver and no download. The pages come from the same server (and deployed
nginx configuration) as the rest of the stage, over loopback, where a browser treats plain http as a secure context.

    firefox_smoke.py BASE_URL [PATH...]     run against a server that is already up
"""
import itertools
import json
import os
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import time

FIREFOX = ("firefox-esr", "firefox")
# Visited without a session when the server answers 200 (a module that is not installed has no page).
PUBLIC_PATHS = ("/", "/web/login", "/events", "/clubs", "/news", "/repeaters", "/nets", "/shop")
LOGGED_IN_PATH = "/odoo"
# Logged at error level, but not a fault of the page under test. Add an entry only with the reason.
EXPECTED = (
    r"\(Report-Only policy\)",  # Firefox logs these as errors; the deployed report-only policy blocks nothing
    # A new database's website theme still asks Google Fonts for Inter and the deployed policy refuses it. https://hams.com/
    # did not ask for it on 2027-01-01 (its website settings are not a new database's).
    r"blocked a style \(style-src-elem\) at https://fonts\.googleapis\.com/",
)
SETTLE_SECONDS = 3.0
TIMEOUT = 90
PREFS = {
    # Nothing leaves the machine: no updates, telemetry or background fetches.
    "app.update.disabledForTesting": True,
    "datareporting.policy.dataSubmissionEnabled": False,
    "toolkit.telemetry.reportingpolicy.firstRun": False,
    "network.captive-portal-service.enabled": False,
    "network.connectivity-service.enabled": False,
    "browser.safebrowsing.downloads.remote.enabled": False,
    "services.settings.server": "data:,#remote-settings-dummy/v1",
}


# [@ANCHOR: firefox_smoke:find_firefox]
def find_firefox():
    return next((path for path in map(shutil.which, FIREFOX) if path), None)


# [@ANCHOR: firefox_smoke:Bidi]
class Bidi:
    """One WebDriver BiDi session. Events that arrive while a command waits for its answer are kept in `events`."""

    def __init__(self, link):
        self.link = link
        self.ids = itertools.count(1)
        self.events = []

    def command(self, method, **params):
        number = next(self.ids)
        self.link.send(json.dumps({"id": number, "method": method, "params": params}))
        deadline = time.monotonic() + TIMEOUT
        while time.monotonic() < deadline:
            message = json.loads(self.link.recv())
            if message.get("type") == "event":
                self.events.append(message)
            elif message.get("id") == number:
                if message.get("type") == "error":
                    raise RuntimeError("%s: %s" % (method, message.get("message")))
                return message["result"]
        raise RuntimeError("%s: no answer within %ds" % (method, TIMEOUT))

    def drain(self, seconds):
        """Collect the events of the next `seconds` (scripts that fail after the load event)."""
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            time.sleep(0.2)
            self.command("browsingContext.getTree")

    def evaluate(self, context, expression):
        result = self.command("script.evaluate", expression=expression, target={"context": context}, awaitPromise=True)
        if result.get("type") != "success":
            raise RuntimeError("script failed: %s" % result.get("exceptionDetails", {}).get("text"))
        return result["result"].get("value")


# [@ANCHOR: firefox_smoke:script_errors]
def script_errors(events):
    """The uncaught errors and console.error messages among BiDi `log.entryAdded` events."""
    found = []
    for event in events:
        entry = event.get("params", {})
        if event.get("method") == "log.entryAdded" and entry.get("level") == "error":
            where = (entry.get("stackTrace") or {}).get("callFrames") or [{}]
            at = " (%s:%s)" % (where[0]["url"], where[0].get("lineNumber")) if where[0].get("url") else ""
            if any(re.search(pattern, entry.get("text") or "") for pattern in EXPECTED):
                continue
            found.append("%s%s" % ((entry.get("text") or "")[:300], at))
    return found


def _free_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def _connect(port, process):
    import websocket  # python3-websocket, an Odoo dependency

    deadline = time.monotonic() + TIMEOUT
    while True:
        try:
            # Firefox refuses a websocket that sends an Origin header it was not told to allow.
            return websocket.create_connection("ws://127.0.0.1:%d/session" % port, timeout=TIMEOUT, suppress_origin=True)
        except (OSError, websocket.WebSocketException):
            if process.poll() is not None or time.monotonic() > deadline:
                raise RuntimeError("Firefox did not open its BiDi port (exit %s)" % process.poll())
            time.sleep(0.5)


# [@ANCHOR: firefox_smoke:visit]
def visit(bidi, context, url):
    """Load `url` and return the script errors seen, each prefixed with the path."""
    start = len(bidi.events)
    bidi.command("browsingContext.navigate", context=context, url=url, wait="complete")
    bidi.drain(SETTLE_SECONDS)
    return script_errors(bidi.events[start:])


# [@ANCHOR: firefox_smoke:smoke]
def smoke(bidi, base_url, paths, login):
    """Visit `paths`, then sign in through the login form and load the web client. Returns the problems."""
    bidi.command("session.new", capabilities={})
    bidi.command("session.subscribe", events=["log.entryAdded"])
    context = bidi.command("browsingContext.create", type="tab")["context"]
    problems = []
    for path in paths:
        problems += ["%s: %s" % (path, error) for error in visit(bidi, context, base_url + path)]
    if login:
        visit(bidi, context, base_url + "/web/login")
        bidi.evaluate(context, "document.querySelector('input[name=login]').value = %s;"
                               "document.querySelector('input[name=password]').value = %s;" % tuple(map(json.dumps, login)))
        start = len(bidi.events)
        bidi.evaluate(context, "setTimeout(() => document.querySelector('.oe_login_form').requestSubmit(), 0)")
        bidi.drain(SETTLE_SECONDS)
        visit(bidi, context, base_url + LOGGED_IN_PATH)
        bidi.drain(SETTLE_SECONDS * 3)
        if not bidi.evaluate(context, "!!document.querySelector('.o_web_client .o_main_navbar')"):
            problems.append("%s: the web client did not draw its menu bar" % LOGGED_IN_PATH)
        problems += ["%s: %s" % (LOGGED_IN_PATH, error) for error in script_errors(bidi.events[start:])]
    return problems


# [@ANCHOR: firefox_smoke:check]
def check(base_url, paths, login=None, firefox=None):
    """Start a Firefox of our own with a new profile, run `smoke`, and raise RuntimeError listing every problem."""
    firefox = firefox or find_firefox()
    home = tempfile.mkdtemp(prefix="firefox_smoke_")
    process = None
    try:
        profile = os.path.join(home, "profile")
        os.mkdir(profile)
        with open(os.path.join(profile, "user.js"), "w", encoding="utf-8") as handle:
            handle.write("".join("user_pref(%s, %s);\n" % (json.dumps(k), json.dumps(v)) for k, v in PREFS.items()))
        port = _free_port()
        with open(os.path.join(home, "firefox.log"), "wb") as log:
            process = subprocess.Popen([firefox, "--headless", "--no-remote", "--remote-debugging-port", str(port), "--profile", profile],
                                       env=dict(os.environ, HOME=home), stdout=log, stderr=subprocess.STDOUT)
        link = _connect(port, process)
        try:
            problems = smoke(Bidi(link), base_url, paths, login)
        finally:
            link.close()
    finally:
        if process is not None:
            process.terminate()
            try:
                process.wait(timeout=30)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()
        shutil.rmtree(home, ignore_errors=True)
    if problems:
        raise RuntimeError("%d script errors in Firefox:\n  %s" % (len(problems), "\n  ".join(problems[:30])))


if __name__ == "__main__":
    check(sys.argv[1], sys.argv[2:] or ["/"])
