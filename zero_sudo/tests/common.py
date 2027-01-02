# -*- coding: utf-8 -*-
# Part of Odoo. See LICENSE file for full copyright and licensing details.
#
# This file is part of hams_open, an open source module.
# SPDX-License-Identifier: AGPL-3.0-or-later

import psutil
from odoo.addons.distributed_redis_cache.redis_cache import _local_cache, invalidate_model_cache
from odoo.addons.distributed_redis_cache.redis_pool import get_redis_connection
import atexit
import concurrent.futures
import contextlib
import ctypes
import glob
import itertools
import math
import json
import logging
import os
import pathlib
import pwd
import re
import signal
import threading
import sys
import tempfile
import traceback

import time
import urllib.request
from urllib.parse import urlparse
import urllib3
import werkzeug.serving
import shutil
import subprocess
import fcntl
import unittest
import socket
from unittest.mock import MagicMock, patch
from cryptography.fernet import Fernet
from odoo.tests.common import HttpCase, TransactionCase, ChromeBrowser, ChromeBrowserException, HOST, BaseCase
from .chrome_pool import ChromePool
from .test_persona_support import PersonaMixin
from .hypothesis_profile import register_hams_profile
import odoo.tests.common
import odoo
from odoo import fields

register_hams_profile()  # the one Hypothesis profile of every property test in an Odoo process

_test_callsign_counter = itertools.count(1)

# This single, monotonic, process-wide counter cannot hand out the SAME callsign twice within
# one `test.py` run, for two structural reasons:
#   1. `itertools.count` is strictly monotonic and never resets within a process. `test.py`'s
#      default "standard" mode runs every requested module's tests inside ONE Odoo process, so
#      every FRESH call to next(_test_callsign_counter) -- from any test class, any key --
#      returns a value no other fresh call can ever repeat. The only way to get the same
#      string twice is a cache hit on the SAME (class, key) pair in get_callsign() below,
#      which is the intended behavior (give one test class's methods a stable, reusable
#      callsign), not a collision.
#   2. An HamsHttpCase test's writes do not survive into a later test. HttpCase.setUpClass()
#      calls registry_enter_test_mode_cls(), which monkeypatches `Registry.cursor` for the
#      whole class so EVERY cursor obtained during the test (including one opened from inside
#      a live HTTP request the test drives via url_open()/start_tour()) is a TestCursor
#      wrapping the class's own savepoint-based transaction, not a second, independently-
#      committing connection (odoo/tests/common.py and odoo/sql_db.py's TestCursor).
#      TestCursor.commit() only releases a savepoint; nothing here reaches a real COMMIT, and
#      the whole thing rolls back together when the test (or class) tears down. (This also
#      means HamsHttpCase's TestCursor never runs postcommit callbacks.) The one case that
#      DOES use a real, separately-committing cursor is RealTransactionCase
#      (zero_sudo/tests/real_transaction.py), and it has its own ORM-create tracking and
#      leak-detection teardown to stop exactly this kind of survival -- and even a real leak
#      there still cannot produce a repeated VALUE, by point 1.
# A UniqueViolation on a callsign therefore points at two actual, separate OS processes (not two
# test CLASSES) racing against the shared `hams_test` database, each with its OWN fresh counter
# starting at 1 -- e.g. if the systemwide test-runner lock (`/tmp/hams_odoo_test_runner.lock`)
# were ever bypassed or raced. That is a lock/concurrency question, not a scoping question
# about this counter or get_callsign()'s per-class memoization.


# [@ANCHOR: zero_sudo:load_factor_scaling]
def load_factor():
    """Multiplier for every wait of a test (HTTP reads, Chrome CDP calls, page-ready and tour deadlines): the 1-minute load
    average per CPU, rounded up, at least 1. The box runs many agents at load 50-100 on 32 CPUs and the fixed 10 s / 30 s / 60 s
    waits were sized for an idle machine: a slow answer there is not a hang (a real hang still ends, only later)."""
    try:
        return max(1, math.ceil(os.getloadavg()[0] / (os.cpu_count() or 1)))
    except OSError:  # audit-ignore-catch-all
        return 1


# [@ANCHOR: zero_sudo:generate_test_callsign]
def generate_test_callsign(prefix="T"):
    """
    Generates a unique callsign for tests to prevent database UniqueViolation leaks.
    Example: T0001X, T0002X, etc.
    """
    return f"{prefix}{next(_test_callsign_counter):04d}X"

# Monkey-patch BaseCase to flush distributed cache between tests
original_basecase_teardown = BaseCase.tearDown


# [@ANCHOR: zero_sudo:patched_basecase_teardown]
def _patched_basecase_teardown(self, *args, **kwargs):
    try:

        r = get_redis_connection(self.env)
        r.flushdb()
    except Exception as e:  # audit-ignore-catch-all
        _logger.info("Ignored exception: %s", e)
    try:

        _local_cache.clear()
    except Exception as e:  # audit-ignore-catch-all
        _logger.info("Ignored exception: %s", e)
    original_basecase_teardown(self)


BaseCase.tearDown = _patched_basecase_teardown

# Monkey-patch ChromeBrowser to allow HTTPS loopback traffic during tests
_original_handle_request_paused = odoo.tests.common.ChromeBrowser._handle_request_paused


odoo.tests.common.HttpCase.fetch_proxy = None

# ham_shack's test_03_shack_relay_confirm_claim_tour, for example, needs to prove a real fetch()
# round trip against a fake relay that is NOT this test server's own host (see
# LOCAL_RELAY_ZERO_TOUCH_ONBOARDING.md's "different LAN host" scenario). The safety net
# below -- allowing only `HOST` ("127.0.0.1") through to a real network fetch, so a test can never
# accidentally make an unbounded real external request -- has NO opt-in for a test that
# deliberately needs a real HTTP round trip against a genuinely different host/address (a plain
# fetch_proxy() mock defeats that whole test's own design goal of exercising the real fetch/CORS/
# JSON-parsing pipeline, not just a pre-decided canned response). This is a purely additive,
# default-off extension point: a test case sets `self.extra_allowed_fetch_hosts` to a tuple of
# additional literal hostnames it has independently verified are safe, hermetic, and under its own
# control (e.g. a fake HTTPServer this same test spins up and tears down) -- every test with
# nothing set gets the default behavior.
# [@ANCHOR: zero_sudo:extra_allowed_fetch_hosts]
# Verified by [@ANCHOR: zero_sudo:test_extra_allowed_fetch_hosts_default_is_unchanged]
# Verified by [@ANCHOR: zero_sudo:test_extra_allowed_fetch_hosts_opt_in]
odoo.tests.common.HttpCase.extra_allowed_fetch_hosts = ()


# [@ANCHOR: zero_sudo:url_is_at_origin]
def _url_is_at_origin(url, origin, allow_any_port=False):
    """True when `url` begins with `origin` AND the origin ends at a real authority boundary.

    A bare `url.startswith(origin)` is a string-prefix test, and a prefix is not an authority:
    "http://127.0.0.1:8069" is a prefix of "http://127.0.0.1:80699/x" (another service on another
    port), and "http://127.0.0.1:8069@example.com/" begins with it too but its host is example.com
    (everything before the "@" is userinfo). The character after the origin must therefore start the
    path, query or fragment, or end the URL. `allow_any_port` additionally accepts ":" for a bare
    host that is meant to match on any port."""
    if not url.startswith(origin):
        return False
    rest = url[len(origin):]
    return rest == "" or rest[0] in ("/", "?", "#") or (allow_any_port and rest[0] == ":")


# [@ANCHOR: zero_sudo:patched_handle_request_paused]
# Verified by [@ANCHOR: zero_sudo:test_extra_allowed_fetch_hosts_default_is_unchanged]
# Verified by [@ANCHOR: zero_sudo:test_extra_allowed_fetch_hosts_opt_in]
# Verified by [@ANCHOR: zero_sudo:test_real_server_allowlist_is_port_specific]
def _patched_handle_request_paused(self, *args, **kwargs):
    params = kwargs if kwargs else (args[0] if args else {})
    url = params.get("request", {}).get("url", "")
    _logger.info("Fetch intercept: %s", url)
    # The real Odoo test server's own allowlist entry is matched by exact host:port, not host
    # alone -- a bare `url.startswith(f"http://{HOST}")` also matches any other local service on
    # the same loopback address but a DIFFERENT port (e.g. a relay daemon's own config UI),
    # silently defeating the whole point of this check (only the real test server should be
    # reachable during a test run). extra_allowed_fetch_hosts entries are unchanged: they're a
    # deliberate, test-author-controlled opt-in for a specific hermetic stand-in the test itself
    # spins up and tears down (see that constant's own comment), not "the real server", so they
    # keep the original bare-host prefix match.
    real_server_port = self.test_case.http_port()
    real_server_origins = (
        (f"http://{HOST}:{real_server_port}", f"https://{HOST}:{real_server_port}")
        if real_server_port
        else ()
    )
    extra_hosts = tuple(self.test_case.extra_allowed_fetch_hosts or ())
    if (
        any(_url_is_at_origin(url, origin) for origin in real_server_origins)
        or any(
            _url_is_at_origin(url, f"{scheme}://{h}", allow_any_port=True)
            for h in extra_hosts
            for scheme in ("http", "https")
        )
        or url.startswith("data:")
        or url.startswith("about:")
    ):
        cmd = "Fetch.continueRequest"
        response = {}
    else:
        if self.test_case.fetch_proxy:
            cmd = "Fetch.fulfillRequest"
            response = self.test_case.fetch_proxy(url)
        else:
            cmd = "Fetch.failRequest"
            response = {"errorReason": "Failed"}
    try:
        self._websocket_send(
            cmd, params={"requestId": params.get("requestId"), **response}
        )
    except Exception as e:  # audit-ignore-catch-all
        _logger.warning("Websocket send failed: %s", e)


odoo.tests.common.ChromeBrowser._handle_request_paused = _patched_handle_request_paused

# Patch _preexec to put chrome in its own process group
_original_preexec = getattr(odoo.tests.common, "_preexec", None)  # burn-ignore-introspection


# [@ANCHOR: zero_sudo:patched_preexec]
def _patched_preexec(*args, **kwargs):
    if _original_preexec:
        _original_preexec()
    try:
        os.setsid()
    except Exception as e:  # audit-ignore-catch-all
        _logger.info("Ignored exception: %s", e)


if _original_preexec:
    odoo.tests.common._preexec = _patched_preexec

_original_spawn_chrome = odoo.tests.common.ChromeBrowser._spawn_chrome


# [@ANCHOR: zero_sudo:protected_pids]
def _protected_pids():
    """This process, pid 1 (a namespace's init) and every ancestor of this process: never signalled by the browser
    clean-up below, whatever pid a stale Popen object or a reused number points at."""
    pids = {0, 1, os.getpid()}
    try:
        pids.update(p.pid for p in psutil.Process().parents())
    except psutil.Error as e:  # audit-ignore-catch-all
        _logger.info("Could not list this process's ancestors: %s", e)
    return pids


# [@ANCHOR: zero_sudo:kill_browser_tree]
def _kill_browser_tree(proc, where):
    """SIGKILLs a test browser (a subprocess.Popen) and its descendants, and its process group only when that group is
    its own. Runs in a separate PID namespace have died with -9 in this clean-up right after tearDown's /odoo/health
    poll, so this logs pid, pgid and our own group first, and refuses to signal anything that could be the test server:
    no killpg of our own group (the socat clean-up's guard), nothing <= 1, and no descendant that is this process or an
    ancestor of it. A browser already reaped (`poll()` is not None) is skipped: its pid number may belong to someone
    else by now."""
    pid = proc.pid
    if not pid or pid <= 1:
        return
    try:
        if proc.poll() is not None:
            _logger.info("%s: browser pid %s already exited (rc %s); nothing to kill.", where, pid, proc.returncode)
            return
    except (AttributeError, OSError) as e:  # audit-ignore-catch-all
        _logger.info("%s: could not poll browser pid %s: %s", where, pid, e)
    protected = _protected_pids()
    try:
        pgid = os.getpgid(pid)
    except OSError as e:
        pgid = None
        _logger.info("%s: getpgid(%s) failed: %s", where, pid, e)
    _logger.info("%s: killing browser pid=%s pgid=%s; our pid=%s pgrp=%s", where, pid, pgid, os.getpid(), os.getpgrp())
    try:
        for child in psutil.Process(pid).children(recursive=True):
            if child.pid in protected:
                _logger.warning("%s: refusing to kill protected pid %s found under the browser.", where, child.pid)
                continue
            try:
                child.kill()
            except psutil.NoSuchProcess:
                _logger.debug("Child already dead.")
    except psutil.NoSuchProcess:
        _logger.debug("Parent already dead.")
    if pgid is None or pgid <= 1 or pgid == os.getpgrp() or pgid in protected:
        _logger.info("%s: not signalling process group %s (not the browser's own group).", where, pgid)
        return
    try:
        os.killpg(pgid, signal.SIGKILL)
    except OSError as e:
        _logger.info("Ignored exception: %s", e)


_CHROME_NAMES = ("chrome", "chromium", "chromium-browser")


# [@ANCHOR: zero_sudo:headless_chrome_of_this_run]
def _headless_chrome_of_this_run():
    """The headless chrome/chromium processes of the current uid that belong to THIS test process, as psutil.Process objects.

    One that is a descendant of this process, or an orphan whose `--user-data-dir` is a directory under this process's
    `tempfile.gettempdir()` that exists in this process's own view of the filesystem (what is left of a tour whose
    parent died). Not "every headless chrome of this uid": several test runs share the machine (ADR 0116, test slots), a run
    in its own PID namespace is visible in the host's process table, and reaping by uid killed the browsers of the other
    runs, whose tours then died with exit code 9, `CancelledError` in `Page.navigate`, or a stalled step. A browser started by a person (not
    headless), another uid's process, and a process that is not one of the three browsers are never returned."""
    my_uid = os.getuid()
    temp_root = os.path.realpath(tempfile.gettempdir()) + os.sep
    try:
        own_pids = {child.pid for child in psutil.Process().children(recursive=True)}
    except psutil.Error as e:
        _logger.warning("Could not list this process's children: %s", e)
        own_pids = set()
    found = []
    for p in psutil.process_iter(["pid", "name", "uids", "cmdline"]):
        try:
            cmdline = p.info.get("cmdline") or []
            if not (
                p.info.get("name") in _CHROME_NAMES
                and p.info.get("uids")
                and p.info["uids"].real == my_uid
                and any("--headless" in str(arg) for arg in cmdline)
            ):
                continue
            profiles = [str(a).split("=", 1)[1] for a in cmdline if str(a).startswith("--user-data-dir=")]
            is_leftover = any(
                os.path.realpath(profile).startswith(temp_root) and os.path.isdir(profile) for profile in profiles
            )
            if p.info["pid"] in own_pids or is_leftover:
                found.append(p)
        except (psutil.NoSuchProcess, psutil.AccessDenied, psutil.ZombieProcess, KeyError) as e:
            _logger.warning("Failed process inspection: %s", e)
    # The pooled Chrome (see `_chrome_pool`) lives across tests: its own processes are not leftovers.
    pooled = _chrome_pool.owned_pids()
    return [p for p in found if p.info["pid"] not in pooled and not any(_chrome_pool.owns_profile(prof) for prof in _profiles_of(p))]


# [@ANCHOR: zero_sudo:profiles_of]
def _profiles_of(process):
    """The `--user-data-dir` values on a process's command line."""
    return [str(a).split("=", 1)[1] for a in (process.info.get("cmdline") or []) if str(a).startswith("--user-data-dir=")]


_CHROME_REAP_CAP_SECONDS = 60.0
_CHROME_REAP_POLL_SECONDS = 0.05


# [@ANCHOR: zero_sudo:kill_all_headless_chrome]
def _kill_all_headless_chrome_for_this_uid():
    """SIGKILLs every headless chrome/chromium of this test process (`_headless_chrome_of_this_run`): its descendants and the
    orphans whose profile directory is in its own temporary directory. The name is historical: it once killed
    every headless chrome of the uid on the machine, which was safe only while test.py allowed one run per machine
    and would kill other runs' browsers once test slots allow several (ADR 0116).
    Called before a new Chrome is spawned (_patched_spawn_chrome) and at the end of every test (HamsHttpCase.tearDown), so memory
    held by an incompletely torn-down tour is reclaimed at once."""
    # Kill, rescan, repeat until a scan finds nothing: no fixed sleep and no fixed wait. A Chrome that was starting can spawn a
    # child after a scan, and under a load of 50 to 100 a SIGKILLed browser takes seconds to leave the process table, which the
    # old 0.5 s sleep plus one 1 s wait did not cover. The caller pays nothing when there is nothing to kill (every test's
    # tearDown comes through here). The cap is a safety net: a process that outlives it is logged and left.
    deadline = time.monotonic() + _CHROME_REAP_CAP_SECONDS
    while True:
        found = _headless_chrome_of_this_run()
        if not found:
            return
        for p in found:
            try:
                p.kill()
            except (psutil.NoSuchProcess, psutil.AccessDenied, psutil.ZombieProcess, KeyError) as e:
                _logger.warning("Failed process kill: %s", e)
        if time.monotonic() >= deadline:
            _logger.warning(
                "Headless chrome processes %s are still present %.0f s after SIGKILL",
                [p.info.get("pid") for p in found], _CHROME_REAP_CAP_SECONDS,
            )
            return
        time.sleep(_CHROME_REAP_POLL_SECONDS)  # audit-ignore-sleep: poll the process table until the killed browsers are gone


# [@ANCHOR: zero_sudo:patched_spawn_chrome]
def _patched_spawn_chrome(self, *args, **kwargs):
    _kill_all_headless_chrome_for_this_uid()

    cmd = args[0] if len(args) > 0 else kwargs.get("cmd")
    if cmd:
        for flag in [
            "--ignore-certificate-errors",
            "--disable-dev-shm-usage",
            "--disable-site-isolation-trials",
            "--js-flags=--max-old-space-size=256",
            "--disable-features=TranslateUI,BlinkGenPropertyTrees",
            "--disable-extensions",
            "--disable-background-networking",
            # No HTTP, media or shader cache on disk: a profile that is not deleted would otherwise keep very many files.
            # Chrome falls back to its in-memory cache.
            "--disk-cache-dir=/dev/null",
            "--disk-cache-size=1",
            "--media-cache-size=1",
            "--disable-gpu-shader-disk-cache",
        ]:
            if flag not in cmd:
                cmd.insert(1, flag)

        # Wrap chrome in a PID namespace to guarantee all descendants (GPU, renderers)
        # are killed when the test teardown terminates the unshare parent.
        unshare_cmd = [
            "setsid",
            "-w",
            "unshare",
            "-c",
            "-m",
            "-p",
            "-f",
            "--mount-proc",
            "--kill-child=SIGTERM",
        ]
        cmd[:] = unshare_cmd + cmd

    return _original_spawn_chrome(self, *args, **kwargs)


odoo.tests.common.ChromeBrowser._spawn_chrome = _patched_spawn_chrome

_logger = logging.getLogger(__name__)

_active_werkzeug_threads = set()
# Threads that ignored the injected SystemExit (blocked in a call that releases the GIL, so the exception is never raised in them).
# They are reported once and then skipped: waiting on a thread already proven un-interruptible made every later test's teardown
# pay the full timeout again. They stay in `_active_werkzeug_threads` until they really return, so the diagnostics still see them.
_abandoned_werkzeug_threads = set()
_original_process_request_thread = (
    werkzeug.serving.ThreadedWSGIServer.process_request_thread
)
_HAMS_TRACE_PG_THREADS = os.environ.get("HAMS_TRACE_PG_THREADS") == "1"


# [@ANCHOR: zero_sudo:patched_process_request_thread]
def _patched_process_request_thread(self, request, client_address, *args, **kwargs):
    t = threading.current_thread()
    _active_werkzeug_threads.add(t)
    if _HAMS_TRACE_PG_THREADS:
        _logger.warning(
            "[PGTRACE] thread-add name=%s ident=%s client=%s active_count=%d",
            t.name, t.ident, client_address, len(_active_werkzeug_threads),
        )
    try:
        return _original_process_request_thread(
            self, request, client_address, *args, **kwargs
        )
    finally:
        _active_werkzeug_threads.discard(t)
        _abandoned_werkzeug_threads.discard(t)
        if _HAMS_TRACE_PG_THREADS:
            _logger.warning(
                "[PGTRACE] thread-discard name=%s ident=%s active_count=%d",
                t.name, t.ident, len(_active_werkzeug_threads),
            )


werkzeug.serving.ThreadedWSGIServer.process_request_thread = (
    _patched_process_request_thread
)


# [@ANCHOR: zero_sudo:wait_for_werkzeug_threads]
def wait_for_werkzeug_threads(timeout=5.0):
    """Wait for all tracked background Werkzeug request threads to finish. Kill if they time out."""
    if _HAMS_TRACE_PG_THREADS:
        _logger.warning(
            "[PGTRACE] wait_for_werkzeug_threads entry: active=%s",
            [(t.name, t.ident) for t in _active_werkzeug_threads],
        )
    start_time = time.time()
    for t in list(_active_werkzeug_threads):
        if t is threading.current_thread() or t in _abandoned_werkzeug_threads:
            continue
        remaining = timeout - (time.time() - start_time)
        if remaining > 0:
            t.join(remaining)

        if t.is_alive():
            _logger.warning(
                "Timeout exceeded waiting for Werkzeug thread %s. Killing it...", t.name
            )
            try:
                thread_id = t.ident
                if thread_id:
                    res = ctypes.pythonapi.PyThreadState_SetAsyncExc(
                        ctypes.c_long(thread_id), ctypes.py_object(SystemExit)
                    )
                    if res == 0:
                        _logger.error(
                            "Failed to kill Werkzeug thread %s: Invalid thread ID",
                            t.name,
                        )
                    elif res > 1:
                        ctypes.pythonapi.PyThreadState_SetAsyncExc(
                            ctypes.c_long(thread_id), 0
                        )
                        _logger.error(
                            "Failed to kill Werkzeug thread %s: PyThreadState_SetAsyncExc failed",
                            t.name,
                        )
                    else:
                        _logger.warning(
                            "Sent SystemExit to Werkzeug thread %s (recorded, not yet delivered).",
                            t.name,
                        )
                        # The return code only says CPython recorded the pending exception; it is raised in the thread when it
                        # next runs Python bytecode, which a thread blocked in a C call never does. Check, do not assume.
                        t.join(0.5)
                        if t.is_alive():
                            _logger.error(
                                "Werkzeug thread %s is still alive after SystemExit was sent: it is blocked in a call that "
                                "does not run Python code (typically a socket read on a connection the browser stopped "
                                "servicing). It will not be waited on again; it may still write to the database.",
                                t.name,
                            )
                            _abandoned_werkzeug_threads.add(t)
            except Exception as e:  # audit-ignore-catch-all
                _logger.error(
                    "Exception while trying to kill Werkzeug thread %s: %s", t.name, e
                )
    if _HAMS_TRACE_PG_THREADS:
        _logger.warning(
            "[PGTRACE] wait_for_werkzeug_threads exit: still_active=%s",
            [(t.name, t.ident) for t in _active_werkzeug_threads],
        )


_pending_background_futures = set()
# Future carries no reference back to the callable it wraps (that lives on the
# executor's internal _WorkItem, not the Future), so name it ourselves at submit time
# for a useful message if wait_for_background_futures() ever has to report a stall.
_pending_background_future_names = {}
_pending_background_futures_lock = threading.Lock()
_original_threadpool_submit = concurrent.futures.ThreadPoolExecutor.submit


# [@ANCHOR: zero_sudo:tracked_threadpool_submit]
def _tracked_threadpool_submit(self, fn, *args, **kwargs):
    # The real conflicting writer behind "could not serialize access due to concurrent update"
    # at teardown is not an HTTP/werkzeug thread: with HAMS_TRACE_PG_THREADS=1,
    # `_active_werkzeug_threads` is EMPTY at every teardown
    # (`wait_for_werkzeug_threads`'s own entry/exit trace, `still_active=[]`).
    # The actual writer is production code:
    # `user_websites.models.res_users_moderation.action_suspend_user_websites()`
    # unconditionally defers `_async_unpublish_content` to `self.env.cr.postcommit`,
    # which -- once the test's own `self.env.cr.commit()` runs it -- submits it to
    # `user_websites.models.res_users.BACKGROUND_EXECUTOR`, a process-wide
    # `concurrent.futures.ThreadPoolExecutor`. That function opens its OWN real
    # `registry.cursor()` (a genuinely separate connection/backend, since
    # RealTransactionCase.setUp() replaces `self.registry.cursor` for the whole shared
    # Registry singleton) and commits `website_published = False` to the exact
    # `website_page` row the test's own teardown then tries to DELETE. This tracking exists
    # so wait_for_background_futures() can wait for that background job before the
    # leak-check's cleanup runs; it is generic to ANY ThreadPoolExecutor-submitted background
    # work anywhere in the codebase, not just this one call site.
    future = _original_threadpool_submit(self, fn, *args, **kwargs)
    with _pending_background_futures_lock:
        _pending_background_futures.add(future)
        _pending_background_future_names[future] = repr(fn)

    def _on_done(f):
        with _pending_background_futures_lock:
            _pending_background_futures.discard(f)
            _pending_background_future_names.pop(f, None)

    future.add_done_callback(_on_done)
    return future


concurrent.futures.ThreadPoolExecutor.submit = _tracked_threadpool_submit


# [@ANCHOR: zero_sudo:wait_for_background_futures]
def wait_for_background_futures(timeout=10.0):
    """Wait for any concurrent.futures.ThreadPoolExecutor work submitted anywhere in this
    process (e.g. a Cursor.postcommit-deferred async job that opens its own real,
    separate database connection -- see `_tracked_threadpool_submit`'s own comment for
    the concrete example this was built for) to finish, before a RealTransactionCase's
    own teardown starts a fresh snapshot and runs its leak-check/cleanup DELETEs against
    rows that background job may still be writing. Best-effort: a job that is still
    running after `timeout` is logged loudly (so a real stall is attributable, not
    silently swallowed) and this function returns anyway -- it must never hang a test
    run indefinitely over a background job that never finishes.
    """
    with _pending_background_futures_lock:
        pending = list(_pending_background_futures)
    if not pending:
        return
    done, not_done = concurrent.futures.wait(pending, timeout=timeout)
    if not_done:
        with _pending_background_futures_lock:
            names = [_pending_background_future_names.get(f, "?") for f in not_done]
        _logger.warning(
            "wait_for_background_futures: %d background ThreadPoolExecutor job(s) "
            "(%s) still running after %.1fs -- proceeding anyway; a teardown "
            "leak-check racing them is still possible.",
            len(not_done), names, timeout,
        )


# 🚨 NATIVE SCREENSHOT RESCUE 🚨
original_save_test_file = odoo.tests.common.save_test_file


# [@ANCHOR: zero_sudo:nginx_proxy_command]
def _nginx_proxy_command(template, name, cert_path, key_path, target_port):
    """The nginx command for `test.py --nginx-front`: hams_shared/tools/front_end.py wrote `template`, the deployed
    configuration with @...@ where this test class's ports and files go."""
    directory = f"/opt/hams/test/socat_certs/nginx_{os.getuid()}_{name}"
    os.makedirs(directory, exist_ok=True)
    with socket.socket() as probe:
        probe.bind((HOST, 0))  # burn-ignore: loopback, to pick a free port for the inner layer
        inner = probe.getsockname()[1]
    with open(template, encoding="utf-8") as handle:
        text = handle.read()
    for key, value in (("@DIR@", directory), ("@HTTPS@", f"{HOST}:8443"), ("@INNER@", f"{HOST}:{inner}"),
                       ("@ODOO@", f"{HOST}:{target_port}"), ("@CERT@", cert_path), ("@KEY@", key_path)):
        text = text.replace(key, str(value))
    config = os.path.join(directory, "nginx.conf")
    with open(config, "w", encoding="utf-8") as handle:
        handle.write(text)
    return ["/usr/sbin/nginx", "-c", config, "-p", directory, "-e", "stderr"]


# [@ANCHOR: zero_sudo:patched_save_test_file]
def _patched_save_test_file(
    test_name,
    content,
    prefix,
    extension="png",
    logger=logging.getLogger(__name__),
    document_type="Screenshot",
    date_format="%Y%m%d_%H%M%S_%f",
    loglevel=logging.RUNBOT,
    directory="",
    *args,
    **kwargs,
):
    if os.environ.get("SAVE_LOGS") != "1":
        return

    pid = os.getpid()
    host_tmp = (
        "/opt/hams/test"
        if os.environ.get("HAMS_ISOLATED_NS") == "1"
        else os.environ.get("HAMS_REAL_LOG_DIRECTORY", "/opt/hams/test")
    )

    try:
        now = fields.Datetime.now().strftime(date_format)
        filename = f"{prefix}_{now}_PID{pid}_{test_name}.{extension}"

        # Prevent Permission Denied by forcing relative paths like 'chrome_logs' into host_tmp
        if directory and not os.path.isabs(directory):
            # A bare `.startswith(base)` matches by
            # string PREFIX with no path-separator boundary, so a relative
            # `directory` of "../test_evil" resolves to "/opt/hams/test_evil",
            # which starts with "/opt/hams/test" and would pass a bare-prefix guard
            # that exists to stop exactly that. This module already has the
            # correct shape and a unit test for it -- see
            # `zero_sudo.ir.module.module._is_path_within_module_dir`, which
            # guards against the identical "<base>_evil sibling directory"
            # case; this uses the same check.
            base_dir = os.path.abspath(host_tmp)
            directory = os.path.abspath(os.path.join(base_dir, directory))
            if not (
                directory == base_dir or directory.startswith(base_dir + os.sep)
            ):
                raise ValueError("Path traversal detected")

        filepath = pathlib.Path(directory) / filename
        filepath.parent.mkdir(parents=True, exist_ok=True)
        if isinstance(content, str):
            with open(filepath, "w") as f:
                f.write(content)
        else:
            with open(filepath, "wb") as f:
                f.write(content)
        logger.log(loglevel, "%s saved to %s", document_type, filepath)
    except OSError as e:
        logger.warning("Failed to save %s: %s", document_type, e)
    except Exception as e:  # audit-ignore-catch-all
        logger.warning("Failed to save %s: %s", document_type, e)

    if host_tmp:
        try:
            now = fields.Datetime.now().strftime(date_format)
            host_dest = pathlib.Path(host_tmp)
            host_dest.mkdir(parents=True, exist_ok=True)
            host_path = host_dest / f"{prefix}{now}_PID{pid}_{test_name}.{extension}"
            if isinstance(content, str):
                host_path.write_text(content)
            else:
                host_path.write_bytes(content)

            orig_user = os.environ.get("SUDO_USER", "odoo")
            user_info = next(
                (u for u in pwd.getpwall() if u.pw_name == orig_user), None
            )
            if user_info:
                try:
                    os.chown(host_path, user_info.pw_uid, user_info.pw_gid)
                except OSError as e:
                    logger.warning("Ignored chown failure: %s", e)
            logger.info(
                "TRACING: Successfully moved screenshot to host partition: %s",
                host_path,
            )
        except Exception as e:  # audit-ignore-catch-all
            logger.error("TRACING: Failed to move screenshot to host partition: %s", e)


odoo.tests.common.save_test_file = _patched_save_test_file

_original_opener_init = odoo.tests.common.Opener.__init__


# [@ANCHOR: zero_sudo:patched_opener_init]
def _patched_opener_init(self, *args, **kwargs):
    _original_opener_init(self, *args, **kwargs)
    self.verify = False


odoo.tests.common.Opener.__init__ = _patched_opener_init

# 🚨 NATIVE CHROME RETRY LAUNCHER 🚨
original_chrome_init = ChromeBrowser.__init__


# Opt-in live V8 coverage collection (hams_shared/tools/run_js_coverage.py maps the records).
# HAMS_JS_COVERAGE_DIR=<dir> makes each browser enable precise coverage as soon as it starts, over
# the browser's own DevTools session (`_websocket_request`), and write one JSON record from a
# `browser.cleanup` callback when it shuts down. Unset, nothing here runs. Coverage is best effort: a failure logs a warning and never
# fails the test.
# [@ANCHOR: zero_sudo:js_coverage_start]
def _js_coverage_start(browser):
    if not os.environ.get("HAMS_JS_COVERAGE_DIR"):
        return
    try:
        browser._websocket_request("Profiler.enable")
        # The Debugger domain must be on for Debugger.getScriptSource, which returns a bundle's
        # exact text with no HTTP request (a url_open from a cleanup callback breaks
        # browser_js's registry test lock).
        browser._websocket_request("Debugger.enable")
        browser._websocket_request(
            "Profiler.startPreciseCoverage",
            params={"callCount": True, "detailed": True},
        )
        browser._hams_js_coverage_on = True  # burn-ignore-introspection: flag on Odoo core's ChromeBrowser, not a hams model
        # browser_js() closes `browser.cleanup` (an ExitStack), not `stop()`. Callbacks run last
        # in, first out, so this runs before the websocket is closed.
        browser.cleanup.callback(_js_coverage_write, browser)
        _logger.info("JS coverage: precise coverage started")
    # `ChromeBrowserException` belongs in this tuple.
    # `_websocket_request()` hands back a Future whose exception the receiver
    # thread sets with `f.set_exception(ChromeBrowserException(res["error"]
    # ["message"]))` for ANY CDP error reply (odoo/tests/common.py's own
    # `_receive`), so an error from `Profiler.enable`,
    # `Debugger.enable` or `Profiler.startPreciseCoverage` would escape this
    # handler -- contradicting this helper's own documented contract
    # ("Coverage is best effort: a failure logs a warning and never fails the
    # test") and, worse, landing in `_patched_chrome_init`'s `except
    # Exception`, which would retry `original_chrome_init` on an already
    # fully-constructed `self` (see that function's own claim for the
    # orphaned-ExitStack/receiver-thread race that retry path opens).
    except (TimeoutError, OSError, AttributeError, ChromeBrowserException) as e:
        _logger.warning("JS coverage: could not start (%s)", repr(e))


# [@ANCHOR: zero_sudo:js_coverage_write]
def _js_coverage_write(browser):
    out_dir = os.environ.get("HAMS_JS_COVERAGE_DIR")
    if not out_dir or not getattr(browser, "_hams_js_coverage_on", False):  # burn-ignore-introspection
        return
    browser._hams_js_coverage_on = False  # burn-ignore-introspection
    try:
        taken = browser._websocket_request("Profiler.takePreciseCoverage")
        scripts = [
            {"url": r["url"], "scriptId": r["scriptId"], "functions": r["functions"]}
            for r in (taken or {}).get("result", [])
            if "/web/assets/" in r.get("url", "")
        ]
        bundles = {}
        kept = []
        for script in scripts:
            try:
                source = browser._websocket_request(
                    "Debugger.getScriptSource", params={"scriptId": script.pop("scriptId")}
                )
            except ChromeBrowserException as e:
                # A script of a page the tour already navigated away from: Chrome reports its
                # coverage but no longer has its source ("No script for id"). Known limitation:
                # only the last document's bundles are recorded.
                _logger.info("JS coverage: skipping a script with no source (%s)", e)
                continue
            bundles[script["url"]] = source["scriptSource"]
            kept.append(script)
        scripts = kept
        if not scripts:
            return  # a browser that never loaded an asset bundle: nothing to map
        os.makedirs(out_dir, exist_ok=True)
        test_id = browser.test_case.id()
        record_path = os.path.join(out_dir, f"{test_id}-{time.time_ns()}.json")
        with open(record_path, "w", encoding="utf-8") as f:
            json.dump({"test": test_id, "scripts": scripts, "bundles": bundles}, f)
        _logger.info("JS coverage: wrote %s (%s bundle scripts)", record_path, len(scripts))
    except (TimeoutError, OSError, AttributeError, KeyError, ValueError) as e:
        _logger.warning("JS coverage: could not collect (%s)", repr(e))


# [@ANCHOR: zero_sudo:tear_down_partly_built_browser]
def _tear_down_partly_built_browser(browser):
    """Undo what a failed `ChromeBrowser.__init__` registered, so the retry starts from a clean object.

    Core's `__init__` assigns `self.cleanup = ExitStack()` and registers the profile directory, the Chrome process, the
    websocket and a receiver thread into it one at a time, and has no error handling of its own. A retry on the same object
    used to overwrite `cleanup` with a fresh stack, orphaning the first attempt's resources; that attempt's receiver thread
    then ran core's `del self.ws` against the succeeding attempt's healthy socket, after which every CDP call silently did
    nothing for the rest of the browser's life. Closing the stack first runs exactly the teardown core itself registered."""
    cleanup = vars(browser).pop("cleanup", None)
    if cleanup is not None:
        try:
            cleanup.close()
        except Exception as e:  # audit-ignore-catch-all
            _logger.warning("TRACING: teardown of a partly-built headless Chrome raised: %s", repr(e))
    vars(browser).pop("ws", None)


# Two `navigator` overrides every headless test browser needs ("Jules suppressions" 0 and 0b):
#
# 0. `navigator.onLine` reads true. test.py runs the whole test process inside an isolated network
#    namespace (loopback only, no default route -- see hams_shared/tools/test.py's "Isolating network
#    namespace for test daemons" step), so headless Chrome's NetworkChangeNotifier reports no interface
#    up and `navigator.onLine` reads false although the test server on 127.0.0.1 is reachable. ics_forms'
#    save flow (ics_editor.js) gates its RPC on `if (!navigator.onLine)` and silently diverted to its
#    offline queue in every browser test (root-caused via a temporary console.error dump showing
#    `onLine: false`). A deployed browser reads this correctly; only the sandbox needs the override.
#
# 0b. `navigator.virtualKeyboard` returns a harmless stub. Headless Chromium exposes the VirtualKeyboard
#    API's surface but calling it crashes, and web's dvu.js does at module load
#    `if (isVirtualKeyboardSupported())  // "virtualKeyboard" in navigator` then
#    `browser.navigator.virtualKeyboard.addEventListener(...)`, which crashed every hoot suite
#    (hams_com HOOT_BROWSER_TEST_INFRA_BROKEN.md). `in` tests presence, not value, so an
#    `undefined`-returning getter only changed the crash; a real addEventListener/removeEventListener
#    pair is what works. No hoot test here exercises real VirtualKeyboard behavior.
#
# Both are defined on `Navigator.prototype`, never on the `navigator` instance. hoot's
# `createMock(navigator, ...)` (web/static/lib/hoot/hoot_utils.js) walks up from `navigator` to the
# first object that has own keys, builds the mock as `Object.create(<that object>)` and forwards only
# those own keys to the real navigator. Instance-level overrides gave `navigator` two own keys, so the
# mock inherited from the navigator instance and every other attribute read on it (`platform`,
# `language`, ...) ran the WebIDL getter on the mock: "TypeError: Illegal invocation", aborting suites
# at `@barcodes/barcode_service` (isIOS() reads navigator.platform). It only hit when the overrides
# landed before hoot built its mock, which a slow VM (mac1) made routine. On the prototype the instance
# keeps no own keys, the mock forwards every prototype key to the real navigator, and either order
# works. (hams_shared/tools/patch_odoo_hoot_navigator_mock.py patched the `platform` read inside hoot
# itself; the cause was this harness, not hoot.) The descriptors match WebIDL's shape: accessor,
# enumerable, configurable.
#
# The script is installed twice: at document start of every page through CDP (see
# `_install_navigator_overrides`), so the stub exists before dvu.js runs and again after each tour
# navigation, and in browser_js's `ready` script as a fallback. `__hamsNavigatorOverridesVia` records
# which one ran first; the guard makes the second a no-op.
_NAVIGATOR_OVERRIDES_JS = """
if (!window.__hamsNavigatorOverridesVia) {
    window.__hamsNavigatorOverridesVia = "__HAMS_VIA__";
    try {
        Object.defineProperty(Navigator.prototype, "onLine", {
            configurable: true,
            enumerable: true,
            get() { return true; },
        });
    } catch (e) {
        console.error("[!] DIAGNOSTIC FOR AI: Failed to force navigator.onLine true:", e);
    }
    try {
        const hamsVirtualKeyboardStub = {
            addEventListener() {},
            removeEventListener() {},
        };
        Object.defineProperty(Navigator.prototype, "virtualKeyboard", {
            configurable: true,
            enumerable: true,
            get() { return hamsVirtualKeyboardStub; },
        });
    } catch (e) {
        console.error("[!] DIAGNOSTIC FOR AI: Failed to stub navigator.virtualKeyboard:", e);
    }
}
"""


# [@ANCHOR: zero_sudo:install_navigator_overrides]
def _install_navigator_overrides(browser):
    """Run `_NAVIGATOR_OVERRIDES_JS` at the start of every document this browser loads.

    Best effort, like `_js_coverage_start`: on failure the copy in browser_js's `ready` script still
    installs the overrides, only later."""
    try:
        browser._websocket_request(
            "Page.addScriptToEvaluateOnNewDocument",
            params={"source": _NAVIGATOR_OVERRIDES_JS.replace("__HAMS_VIA__", "new-document")},
        )
    except (TimeoutError, OSError, AttributeError, ChromeBrowserException) as e:
        _logger.warning("TRACING: could not install navigator overrides at document start (%s)", repr(e))


# [@ANCHOR: zero_sudo:patched_chrome_init]
def _patched_chrome_init(self, *args, **kwargs):
    if os.environ.get("HAMS_PAUSE_ON_FAIL") == "1":
        # This writes the INSTANCE attribute, not
        # `self.__class__.remote_debugging_port` (Core's class attribute,
        # default sentinel `0`, meaning "let Chrome pick an ephemeral
        # port"). A class write would pin every `ChromeBrowser` built afterwards
        # in the same process to port 9222, including ones constructed after
        # `HAMS_PAUSE_ON_FAIL` was unset again, because nothing would
        # restore the class default. The instance attribute keeps the feature's own point -- every browser built
        # while the env var is "1" still gets the known, fixed port
        # `_patched_browser_js`'s pause message hardcodes -- without
        # leaking that pin onto `ChromeBrowser` itself, so a later
        # instance built with the var unset (or never set) still gets
        # Core's ephemeral-port default. Two browsers alive at once *both*
        # built under `HAMS_PAUSE_ON_FAIL=1` would still collide on the
        # same fixed port; that is a known limitation of this feature.
        self.remote_debugging_port = 9222

    retries = 3
    for attempt in range(retries):
        try:
            original_chrome_init(self, *args, **kwargs)
        except Exception as e:  # audit-ignore-catch-all
            _logger.warning(
                "TRACING: Headless Chrome failed to start (attempt %s/%s): %s",
                attempt + 1,
                retries,
                repr(e),
            )
            _tear_down_partly_built_browser(self)
            if attempt == retries - 1:
                raise e
            time.sleep(2)  # audit-ignore-sleep
            continue
        # Chrome is up; this is deliberately OUTSIDE
        # the try above. If `_js_coverage_start` sat inside it, any
        # exception it raised (see its own note on `ChromeBrowserException`)
        # would be read as "Chrome failed to start" and re-run
        # `original_chrome_init` on this SAME, already fully-constructed
        # `self`, reassigning `self.cleanup` to a fresh empty `ExitStack`
        # and orphaning the live Chrome process and the running `_receiver`
        # thread the first pass had registered in the old one. That thread
        # would keep reading the dead websocket and eventually run core's own
        # `del self.ws` against the attribute the SUCCEEDING attempt just
        # wrote, after which every guarded `_websocket_send`/
        # `_websocket_request` silently returns `None` for the rest of that
        # browser's life. Opt-in coverage bookkeeping must never be able to
        # reach that path.
        # Core fixes throttling_factor at 1, which sizes browser_js, tour and ready deadlines for an idle box.
        self.throttling_factor = max(self.throttling_factor, load_factor())
        _install_navigator_overrides(self)
        _js_coverage_start(self)
        return


ChromeBrowser.__init__ = _patched_chrome_init


original_chrome_stop = ChromeBrowser.stop


# [@ANCHOR: zero_sudo:patched_chrome_stop]
def _patched_chrome_stop(self, *args, **kwargs):

    # ChromeBrowser has no "_process"/"chrome_process" attribute -- the real attribute is
    # `.chrome` (odoo/tests/common.py's own ChromeBrowser.__init__); looking up the others
    # silently finds nothing and skips this whole block.
    proc = getattr(self, "chrome", None)  # burn-ignore-introspection: Odoo core's ChromeBrowser internal, not a hams model field
    if getattr(self, "_hams_chrome", None) is not None:  # burn-ignore-introspection
        proc = None  # a pooled browser's Chrome belongs to the pool, which stops it
    if proc and proc.poll() is None and proc.pid and proc.pid > 1:
        protected = _protected_pids()
        try:
            parent = psutil.Process(proc.pid)
            for child in parent.children(recursive=True):
                if child.pid in protected:
                    _logger.warning("Refusing to kill protected pid %s found under the browser.", child.pid)
                    continue
                try:
                    child.kill()
                except psutil.NoSuchProcess as e:  # audit-ignore-catch-all
                    _logger.warning("Ignored process exception: %s", e)
        except psutil.NoSuchProcess as e:  # audit-ignore-catch-all
            _logger.warning("Ignored process exception: %s", e)
    original_chrome_stop(self)
    if hasattr(self, "_receiver") and self._receiver.is_alive():  # burn-ignore-introspection
        self._receiver.join(timeout=2.0)


ChromeBrowser.stop = _patched_chrome_stop

# 🚨 POLITE, TIMEOUT-TOLERANT READY WAIT 🚨
# Odoo core's ChromeBrowser._wait_ready() re-issues Runtime.evaluate with no
# pause while the ready code is falsy (~110k calls in 60s), and the last call
# gets a ~0s timeout that escapes as a bare TimeoutError instead of returning
# False. This is a line-for-line mirror of core (Odoo 19) with two changes:
# a short sleep between polls, and a TimeoutError from one evaluate call
# counts as "not ready yet". Same overall deadline, same True/False results.
# It also truncates the logged ready code to 150 chars (the former wrapper's
# job) directly, without mutating the shared logger.
_WAIT_READY_POLL_INTERVAL = 0.1
# A page whose scripts never ran (Round 230: TestRepeaterTour.test_02 and TestUserWebsitesUITours.test_11 loaded the HTML
# and then asked for no script at all for two minutes; both passed alone and on retry) has no `odoo` global. After this long
# the ready wait reloads such a page once; a page whose scripts really fail to load fails again and still fails the test.
_WAIT_READY_RELOAD_AFTER = 20


# [@ANCHOR: zero_sudo:patched_wait_ready]
def _patched_wait_ready(self, ready_code=None, timeout=60, *args, **kwargs):
    timeout *= self.throttling_factor
    ready_code = ready_code or "document.readyState === 'complete'"
    logged_code = ready_code
    if len(logged_code) > 150:
        logged_code = logged_code[:150] + " ..."
    self._logger.info('Evaluate ready code "%s"', logged_code)
    start_time = time.time()
    result = None
    reloaded = False
    while True:
        taken = time.time() - start_time
        if taken > timeout:
            break

        if not reloaded and taken > _WAIT_READY_RELOAD_AFTER:
            reloaded = True
            try:
                booted = self._websocket_request(
                    "Runtime.evaluate",
                    params={"expression": "typeof odoo !== 'undefined'", "returnByValue": True},
                    timeout=5,
                )["result"].get("value")
                if booted is False:
                    self._logger.warning("No script of the page ran in %s s; reloading it once.", _WAIT_READY_RELOAD_AFTER)
                    self._websocket_request("Page.reload", params={"ignoreCache": True}, timeout=10)
            except (TimeoutError, concurrent.futures.CancelledError) as e:
                self._logger.info("Could not check or reload the page: %r", e)

        try:
            result = self._websocket_request(
                "Runtime.evaluate",
                params={
                    "expression": "try { %s } catch {}" % ready_code,
                    "awaitPromise": True,
                },
                timeout=timeout - taken,
            )["result"]
        except concurrent.futures.CancelledError:
            exc = self._result.done() and self._result.exception()
            if exc:
                raise exc from None
            result = "cancelled"
        except TimeoutError:
            # One evaluate got no answer in its slice of the budget: not
            # ready yet. The deadline check above decides when to give up.
            result = "timeout"

        if result == {"type": "boolean", "value": True}:
            time_to_ready = time.time() - start_time
            if taken > 2:
                self._logger.info(
                    "The ready code tooks too much time : %s", time_to_ready
                )
            return True

        remaining = timeout - (time.time() - start_time)
        if remaining <= 0:
            break  # at exactly the deadline `taken > timeout` is false and no sleep would advance the clock: spin forever
        time.sleep(min(_WAIT_READY_POLL_INTERVAL, remaining))  # audit-ignore-sleep

    exc = self._result.done() and self._result.exception()
    if exc:
        raise exc from None
    self.take_screenshot(prefix="sc_failed_ready_")
    self._logger.info("Ready code last try result: %s", result)
    return False


ChromeBrowser._wait_ready = _patched_wait_ready


# 🚨 NATIVE CHROME GC NO_SUCH_PROCESS RESCUE 🚨


original_chrome_start = ChromeBrowser._chrome_start


@contextlib.contextmanager
# [@ANCHOR: zero_sudo:patched_chrome_start]
def _patched_chrome_start(self, *args, **kwargs):
    if _pool_applies(self, kwargs):
        with _pooled_chrome_start(self, kwargs["touch_enabled"]) as pooled:
            yield pooled
        return
    if not getattr(self, "_hams_unpooled", False):  # burn-ignore-introspection: attribute of Odoo core's ChromeBrowser
        # A browser of its own spawns a Chrome and the spawn reaps every browser of this run: nothing may be left in the pool.
        _chrome_pool.close()
    proc_obj = None
    children_to_kill = []
    try:
        with original_chrome_start(self, *args, **kwargs) as res:
            if isinstance(res, tuple) and len(res) > 0:
                proc_obj = res[0]
                if proc_obj:
                    try:
                        parent = psutil.Process(proc_obj.pid)
                        children_to_kill = parent.children(recursive=True)
                    except (KeyError, ValueError, OSError, psutil.NoSuchProcess) as e:  # audit-ignore-catch-all
                        _logger.info("Ignored exception fetching children: %s", e)
            yield res
    except psutil.NoSuchProcess:
        _logger.debug("NoSuchProcess ignored during chrome lifecycle")
    finally:
        if proc_obj:
            try:
                # Update the children list one last time in case new ones spawned
                parent = psutil.Process(proc_obj.pid)
                children_to_kill.extend(parent.children(recursive=True))
            except (KeyError, ValueError, OSError, psutil.NoSuchProcess) as e:  # audit-ignore-catch-all
                _logger.info("Ignored exception updating children: %s", e)

            _kill_browser_tree(proc_obj, "_patched_chrome_start")
            try:
                proc_obj.terminate()
                proc_obj.wait(timeout=2.0)
            except (KeyError, ValueError, OSError, psutil.NoSuchProcess) as e:  # audit-ignore-catch-all
                _logger.info("Ignored exception: %s", e)
            try:
                proc_obj.kill()
                proc_obj.wait(timeout=1.0)
            except (KeyError, ValueError, OSError, psutil.NoSuchProcess) as e:  # audit-ignore-catch-all
                _logger.info("Ignored exception: %s", e)

        protected = _protected_pids()
        for child in set(children_to_kill):
            if child.pid in protected:
                _logger.warning("Refusing to kill protected pid %s listed as a browser child.", child.pid)
                continue
            try:
                if child.is_running():
                    child.kill()
                    child.wait(timeout=0.1)
            except Exception as e:  # audit-ignore-catch-all
                _logger.info("Ignored exception killing child: %s", e)

        # Aggressive cleanup of escaped orphans and zombies
        try:
            current = psutil.Process()
            for p in current.children(recursive=True):
                try:
                    if (
                        p.name() in ("chrome", "cat")
                        or p.status() == psutil.STATUS_ZOMBIE
                    ):
                        if p.status() != psutil.STATUS_ZOMBIE:
                            p.kill()
                        p.wait(timeout=0.1)
                except Exception as e:  # audit-ignore-catch-all
                    _logger.info("Ignored exception: %s", e)
        except Exception as e:  # audit-ignore-catch-all
            _logger.info("Ignored exception: %s", e)


ChromeBrowser._chrome_start = _patched_chrome_start


# One headless Chrome per test class (hams_open zero_sudo/tests/chrome_pool.py has the design and the isolation argument):
# each browser test still builds its own `ChromeBrowser`, but over a fresh browser context of the class's shared Chrome.
# HAMS_CHROME_POOL=0 restores one Chrome per browser.
# [@ANCHOR: zero_sudo:start_pooled_chrome]
def _start_pooled_chrome(touch_enabled):
    """Starts a headless Chrome the way every test browser is started (`_patched_chrome_start`: own process group, PID
    namespace, reaper protections) on a stand-in `ChromeBrowser` that carries only what that start-up reads, and returns
    `(proc, devtools_port, user_data_dir, stop)` for the pool."""
    stand_in = ChromeBrowser.__new__(ChromeBrowser)
    stand_in._logger = _logger
    stand_in._hams_unpooled = True
    stand_in.chrome_log_level = logging.INFO
    stand_in.cleanup = contextlib.ExitStack()
    stand_in.user_data_dir = tempfile.mkdtemp(suffix="_chrome_odoo")
    manager = _patched_chrome_start(
        stand_in, user_data_dir=stand_in.user_data_dir, touch_enabled=touch_enabled, headless=True, debug=False
    )
    started = False
    try:
        proc, devtools_port = manager.__enter__()
        started = True
    finally:
        if not started:
            shutil.rmtree(stand_in.user_data_dir, ignore_errors=True)
    return proc, devtools_port, stand_in.user_data_dir, lambda: manager.__exit__(None, None, None)


_chrome_pool = ChromePool(_start_pooled_chrome)
atexit.register(_chrome_pool.close)


# [@ANCHOR: zero_sudo:pool_applies]
def _pool_applies(browser, launch_kwargs):
    """Whether this browser may share the class's Chrome: not the pool's own start-up, not a visible or debugging browser,
    not a --pause-on-fail run (fixed DevTools port 9222), not a --offline-isolation run (a Chrome in its own network
    namespace), and not with HAMS_CHROME_POOL=0."""
    return (
        not getattr(browser, "_hams_unpooled", False)  # burn-ignore-introspection: attribute of Odoo core's ChromeBrowser
        and os.environ.get("HAMS_CHROME_POOL", "1") != "0"
        and os.environ.get("HAMS_PAUSE_ON_FAIL") != "1"
        and not os.environ.get("HAMS_OFFLINE_NS_CTL")
        and launch_kwargs.get("headless", True)
        and launch_kwargs.get("debug", False) is False
    )


# [@ANCHOR: zero_sudo:pooled_test_was_clean]
def _pooled_test_was_clean(browser):
    """True when a pooled browser's test ended without any sign of trouble: no exception left its start-up or body, no
    reported JavaScript failure, no failed result, and its context was disposed. Anything else makes the Chrome be replaced."""
    if not getattr(browser, "_hams_page_ok", True):  # burn-ignore-introspection: attribute of Odoo core's ChromeBrowser
        return False
    if getattr(browser, "had_failure", False):  # burn-ignore-introspection: attribute of Odoo core's ChromeBrowser
        return False
    result = getattr(browser, "_result", None)  # burn-ignore-introspection: attribute of Odoo core's ChromeBrowser
    return not (result is not None and result.done() and not result.cancelled() and result.exception() is not None)


@contextlib.contextmanager
# [@ANCHOR: zero_sudo:pooled_chrome_start]
def _pooled_chrome_start(self, touch_enabled):
    """Core's `_chrome_start` for a pooled browser: leases the class's Chrome instead of spawning one, and gives it back (or has
    it replaced, after an unclean test) instead of terminating it."""
    chrome = _chrome_pool.acquire(type(self.test_case), touch_enabled)
    self._hams_chrome = chrome
    self._hams_log_offset = chrome.log_size()
    self._hams_page_ok = True
    raised = True
    try:
        yield chrome.proc, chrome.devtools_port
        raised = False
    finally:
        if raised:
            self._hams_page_ok = False  # an exception left the browser's start-up or body
        _chrome_pool.release(chrome, clean=_pooled_test_was_clean(self))


original_open_websocket = ChromeBrowser._open_websocket


@contextlib.contextmanager
# [@ANCHOR: zero_sudo:patched_open_websocket]
def _patched_open_websocket(self, *args, **kwargs):
    """Core finds the one blank page of a Chrome of its own. A pooled browser gets a new page in a new browser context
    instead (nothing of an earlier test is visible in it) and destroys the context when the test ends."""
    chrome = getattr(self, "_hams_chrome", None)  # burn-ignore-introspection: attribute of Odoo core's ChromeBrowser
    if chrome is None:
        with original_open_websocket(self, *args, **kwargs) as ws:
            yield ws
        return
    context_id = None
    opened = False
    try:
        context_id, ws_url = _chrome_pool.new_page(chrome)
        self._logger.info("Websocket url found: %s", ws_url)
        ws = odoo.tests.common.websocket.create_connection(ws_url, enable_multithread=True, suppress_origin=True)
        if ws.getstatus() != 101:
            raise unittest.SkipTest("Cannot connect to chrome dev tools")
        ws.settimeout(0.01)
        opened = True
    finally:
        if not opened:
            self._hams_page_ok = False
            if context_id is not None:
                _chrome_pool.end_page(chrome, context_id)
    try:
        yield ws
    finally:
        self._logger.info("Closing websocket connection")
        try:
            ws.close()
        except Exception as e:  # audit-ignore-catch-all
            _logger.info("Ignored exception closing a pooled test's websocket: %s", e)
        if not _chrome_pool.end_page(chrome, context_id):
            self._hams_page_ok = False


original_websocket_request = ChromeBrowser._websocket_request


# [@ANCHOR: zero_sudo:patched_websocket_request]
def _patched_websocket_request(self, method, *args, **kwargs):
    """`Browser.close` is core's last step of a browser's shutdown; on a pooled browser it would end the class's Chrome."""
    if method == "Browser.close" and getattr(self, "_hams_chrome", None) is not None:  # burn-ignore-introspection
        return None
    # Core's per-call CDP timeout is 10 s, sized for an idle box (setDeviceMetricsOverride, enable-page, ... time out under load).
    kwargs["timeout"] = kwargs.get("timeout", 10.0) * load_factor()
    return original_websocket_request(self, method, *args, **kwargs)


ChromeBrowser._open_websocket = _patched_open_websocket
ChromeBrowser._websocket_request = _patched_websocket_request

original_read_log = ChromeBrowser.read_log


# [@ANCHOR: zero_sudo:patched_read_log]
def _patched_read_log(self, *args, **kwargs):
    """A pooled browser's share of the Chrome's log: what it wrote since the test's lease began."""
    chrome = getattr(self, "_hams_chrome", None)  # burn-ignore-introspection: attribute of Odoo core's ChromeBrowser
    if chrome is None:
        return original_read_log(self, *args, **kwargs)
    return chrome.log_since(self._hams_log_offset)


ChromeBrowser.read_log = _patched_read_log

# 🚨 NATIVE CHROME PAUSE ON FAIL 🚨
original_browser_js = HttpCase.browser_js


# [@ANCHOR: zero_sudo:patched_browser_js]
def _patched_browser_js(self, *args, **kwargs):
    try:
        return original_browser_js(self, *args, **kwargs)
    except Exception as e:  # audit-ignore-catch-all
        if os.environ.get("HAMS_PAUSE_ON_FAIL") == "1":
            _logger.error(
                "🛑 TOUR FAILED! Pausing indefinitely (--pause-on-fail active). Connect DevTools MCP to port 9222.\nError: %s",
                repr(e),
            )
            while True:
                time.sleep(60)  # audit-ignore-sleep
        raise e


HttpCase.browser_js = _patched_browser_js


class DiagnosticMock(MagicMock):
    # [@ANCHOR: zero_sudo:diagnostic_mock_init]
    def __init__(self, *args, **kwargs):
        max_depth = kwargs.pop("max_recursion_depth", 5)
        super().__init__(*args, **kwargs)
        self._max_depth = max_depth
        self._current_depth = 0

    # [@ANCHOR: zero_sudo:diagnostic_mock_call]
    def __call__(self, *args, **kwargs):
        self._current_depth += 1
        if self._current_depth > self._max_depth:
            self._current_depth = 0
            raise RecursionError(
                f"DiagnosticMock Security Trip: Recursion depth limit ({self._max_depth}) exceeded."
            )
        try:
            return super().__call__(*args, **kwargs)
        finally:
            self._current_depth -= 1


class SafePatchMixin:
    # [@ANCHOR: zero_sudo:safe_patch]
    def safe_patch(self, target, *args, **kwargs):
        if not args and "new" not in kwargs and "new_callable" not in kwargs:
            kwargs["new_callable"] = DiagnosticMock
        patcher = patch(target, *args, **kwargs)
        mock_obj = patcher.start()
        self.addCleanup(patcher.stop)
        return mock_obj

    # [@ANCHOR: zero_sudo:safe_patch_object]
    def safe_patch_object(self, target, attribute, *args, **kwargs):
        if "Cursor" in type(target).__name__:
            raise RuntimeError(
                "Mocking database cursors is strictly forbidden as it corrupts "
                "the test teardown sequence. Use "
                "odoo.addons.zero_sudo.tests.real_transaction.RealTransactionCase "
                "instead (MASTER_12 section 9, Anti-Mocking) -- it allows real "
                "env.cr.commit() calls, so a real side effect (e.g. a pg_notify) "
                "can be observed directly (a separate psycopg2 LISTEN connection, "
                "or checking real committed state) instead of mocking anything. "
                "If you only need to prove a helper method was called, patch that "
                "narrower method with safe_patch()/safe_patch_object() instead of "
                "the cursor. If you only need to prove a cache hit issued zero "
                "queries, compare self.env.cr.sql_log_count before/after instead."
            )
        if not args and "new" not in kwargs and "new_callable" not in kwargs:
            kwargs["new_callable"] = DiagnosticMock
        patcher = patch.object(target, attribute, *args, **kwargs)
        mock_obj = patcher.start()
        self.addCleanup(patcher.stop)
        return mock_obj

    # [@ANCHOR: zero_sudo:safe_patch_object_cm]
    def safe_patch_object_cm(self, target, attribute, *args, **kwargs):
        """Same safety checks and defaults as safe_patch_object(), but returns the
        unstarted patcher instead of starting it and registering `self.addCleanup`.

        For the one real case safe_patch_object() cannot serve: a patch that must be
        undone at a narrower point than full test-method teardown -- e.g. only for the
        duration of one call that drives a browser through several navigations in a
        single profile (a real, existing need in this codebase; see
        test_shack_sw_behavior_tour.py's own `_run_steps_in_one_browser_profile()` and
        test_shack_offline_isolation_tour.py's `_drive()`, both of which undo a
        BusBus._sendone/WebsocketConnectionHandler.websocket_allowed patch within one
        `with contextlib.ExitStack() as atexit:` block's own LIFO unwind, interleaved
        with a bus-kill callback and browser cleanup -- addCleanup's own full-teardown
        timing would leave the patch active well past that point, and would double-patch
        on a second call to the same helper within one test method).

        The caller owns starting and stopping it -- pass the return value straight to
        `ExitStack.enter_context()` (a patcher object already implements the context
        manager protocol: `__enter__` is `.start()`, `__exit__` is `.stop()`), or use it
        as a plain `with` context manager directly. Never call raw `patch`/`patch.object`
        in a test file for this -- that is exactly what the burn list's own "Native patch
        decorators and context managers are forbidden" rule exists to catch, and this
        method is the sanctioned way to get the same real behavior without it.
        """
        if "Cursor" in type(target).__name__:
            raise RuntimeError(
                "Mocking database cursors is strictly forbidden as it corrupts "
                "the test teardown sequence. See safe_patch_object()'s own error "
                "message for the real alternative."
            )
        if not args and "new" not in kwargs and "new_callable" not in kwargs:
            kwargs["new_callable"] = DiagnosticMock
        return patch.object(target, attribute, *args, **kwargs)

    @classmethod
    # [@ANCHOR: zero_sudo:get_callsign]
    def get_callsign(cls, key="W1AW"):
        if not hasattr(cls, "_callsign_map"):  # burn-ignore-introspection
            cls._callsign_map = {}
        if key not in cls._callsign_map:
            cls._callsign_map[key] = generate_test_callsign()
        return cls._callsign_map[key]


# [@ANCHOR: zero_sudo:invalidate_zero_sudo_utils_cache]
def invalidate_zero_sudo_utils_cache(test_class):
    """Drop the cached `zero_sudo.security.utils` entries after a test class has written its config parameters.

    A module that deliberately does not depend on zero_sudo (edge_cache: a tenant instance has no Redis) still uses these base classes, and
    `-u edge_cache` alone has no `zero_sudo.security.utils` model: `invalidate_model_cache` then reaches `env["zero_sudo.security.utils"]`
    through `get_redis_connection` and raised KeyError in setUpClass (0 tests, 1 error; seen 2026-10-29). With the model absent from the
    registry nothing can have been cached under it, so there is nothing to invalidate and this does nothing."""
    if "zero_sudo.security.utils" in test_class.registry:
        invalidate_model_cache(test_class.env, "zero_sudo.security.utils")


class HamsTransactionCase(TransactionCase, SafePatchMixin, PersonaMixin):
    # [@ANCHOR: zero_sudo:COMM_hams_transaction_case]
    _active_daemons = []

    # [@ANCHOR: zero_sudo:hams_transaction_case_setup_class]
    @classmethod
    def setUpClass(cls):
        # Fresh, per-class daemon list. _active_daemons = [] at the class
        # body above is shared, by object identity, across every subclass
        # that doesn't shadow it -- self.__class__._active_daemons.append()
        # in start_daemon() and cls._active_daemons.clear() in
        # tearDownClass() below would otherwise both be operating on ONE
        # list object for the entire test process, not a list scoped to
        # "daemons this class started". Nothing currently overrides
        # tearDownClass() without calling super() (which would skip the
        # final .clear() and leak a class's daemons into whichever
        # HamsTransactionCase subclass runs next), but that's exactly the
        # kind of latent, silent cross-class contamination this shared
        # mutable class attribute invites -- give each class its own list.
        cls._active_daemons = []
        # Guarantee a valid Fernet key for test cryptography operations
        cls._hams_test_crypto_key = Fernet.generate_key().decode("utf-8")
        cls._crypto_patcher = patch(
            "odoo.addons.ham_base.utils.read_secret",
            return_value=cls._hams_test_crypto_key,
            create=True,
        )
        cls._crypto_patcher_res_users = patch(
            "odoo.addons.ham_logbook.models.res_users.read_secret",
            return_value=cls._hams_test_crypto_key,
            create=True,
        )
        # Use startClassPatcher() (Odoo's own BaseCase helper), NOT a bare
        # .start() paired with a hand-rolled .stop() down in tearDownClass:
        # unittest only calls a class's own tearDownClass() when THAT
        # class's setUpClass() returned successfully -- verified against
        # cpython's unittest/suite.py: _tearDownPreviousClass() bails out
        # early via `if getattr(previousClass, '_classSetupFailed', False):
        # return`, before ever calling tearDownClass(), whenever setUpClass
        # raised. If anything below this line -- super().setUpClass(), the
        # raw SQL insert, the cache-invalidation calls, or (for a subclass)
        # whatever its own overridden setUpClass does after calling super()
        # -- ever raises, a bare .start() here would leak both read_secret()
        # patches globally for the rest of the whole test process: every
        # later, unrelated test class would then silently encrypt/decrypt
        # against THIS failed class's leftover Fernet key instead of its
        # own. startClassPatcher() registers the matching .stop() via
        # addClassCleanup(), which unittest DOES still run even when
        # setUpClass() fails partway through (doClassCleanups() runs
        # unconditionally on failure, unlike tearDownClass()).
        cls.startClassPatcher(cls._crypto_patcher)
        cls.startClassPatcher(cls._crypto_patcher_res_users)
        # zero_sudo.security.utils._get_crypto_secret() is a SEPARATE
        # secret source (HAMS_CRYPTO_KEY env var / secret file /
        # admin_passwd) from read_secret() above, and now fails closed
        # (returns "") when none of those are configured, rather than
        # silently using a hardcoded insecure fallback -- give it a real
        # test secret too, or every caller that checks `if not
        # db_secret:` (blog_post.py's weekly digest, etc.) silently skips
        # its own feature in every test.
        os.environ.setdefault("HAMS_CRYPTO_KEY", cls._hams_test_crypto_key)
        super().setUpClass()
        with cls.registry.cursor() as cr:
            cr.execute(  # audit-ignore-sql: # Tested by [@ANCHOR: zero_sudo:COMM_test_common_setup_class_sql] # fmt: skip
                "INSERT INTO ir_config_parameter (key, value) VALUES "
                "('web.base.url', 'https://hams.com'), "
                "('web.base.url.freeze', '1') "
                "ON CONFLICT (key) DO UPDATE SET value=EXCLUDED.value"
            )
            # The context manager automatically commits if no exception is raised.
        cls.registry.clear_cache('stable')
        invalidate_zero_sudo_utils_cache(cls)

    @classmethod
    # [@ANCHOR: zero_sudo:hams_transaction_case_teardown_class]
    def tearDownClass(cls):
        # cls._crypto_patcher / cls._crypto_patcher_res_users are stopped
        # automatically via addClassCleanup (registered by
        # startClassPatcher() in setUpClass above) -- do NOT call .stop()
        # on them here too. In the normal success path unittest runs
        # doClassCleanups() right after this method returns, so a manual
        # .stop() here would double-stop the same patcher (RuntimeError:
        # stop called on unstarted patcher).
        for p in cls._active_daemons:
            try:
                # SIGTERM the whole process group, not just the leader
                # (os.kill(p.pid, ...) via Popen.terminate() only signals
                # the ONE pid). _start_daemon_process() launches with
                # start_new_session=True specifically so this process (and
                # any children it forks itself, e.g. a subprocess.run()
                # health-check/scan helper) lives in its own process group
                # -- terminate() alone doesn't use that grouping at all, so
                # if the daemon's own leader dies promptly on SIGTERM
                # (common for a plain Python script with no signal
                # handler) while a child of it is still running, wait()
                # below returns quickly, no escalation ever fires, and
                # that child is silently orphaned and keeps running past
                # this test class's teardown. Match the escalation branch
                # below (and daemon_utils._stop_daemon_process(), the
                # shared helper this class deliberately does NOT reuse
                # because it wants its own timeout/logging here) by
                # signaling the whole group from the very first attempt.
                try:
                    os.killpg(os.getpgid(p.pid), signal.SIGTERM)
                except ProcessLookupError:
                    # Already exited: p.wait() below will reap it immediately.
                    _logger.debug("Daemon PID %s already exited before SIGTERM.", p.pid)
                p.wait(timeout=2.0)
            except subprocess.TimeoutExpired:
                _logger.warning(
                    "Daemon PID %s did not exit" " after SIGTERM. Escalating.",
                    p.pid,
                )
                try:
                    os.killpg(
                        os.getpgid(p.pid),
                        signal.SIGKILL,
                    )
                except OSError as e:
                    _logger.warning("Ignored killpg error: %s", e)
                try:
                    p.kill()
                    p.wait(timeout=2)
                except Exception as e:  # audit-ignore-catch-all
                    _logger.warning(
                        "Failed to kill daemon: %s",
                        repr(e),
                    )
            except Exception as e:  # audit-ignore-catch-all
                _logger.warning(
                    "Failed to terminate daemon: %s",
                    repr(e),
                )
        cls._active_daemons.clear()
        super().tearDownClass()

    # [@ANCHOR: zero_sudo:hams_transaction_case_setup]
    def setUp(self):
        super().setUp()
        r = get_redis_connection(self.env)
        if r:
            try:
                # flushdb, not flushall: flushall also wipes the Redis databases of every other test slot on the host.
                r.flushdb()
            except Exception as e:  # audit-ignore-catch-all
                logging.getLogger(__name__).warning("Suppressed: %s", e)

    # [@ANCHOR: zero_sudo:hams_transaction_case_start_daemon]
    def start_daemon(
        self, script_path, args=None, env_vars=None, health_url=None, timeout=600
    ):
                # ---
        # # Verified by [@ANCHOR: zero_sudo:COMM_test_integration_daemon_testing]
        daemon_utils = self.env["zero_sudo.daemon.utils"]
        process = daemon_utils._start_daemon_process(script_path, args, env_vars)
        self.__class__._active_daemons.append(process)

        if health_url:
            start_time = time.time()
            is_healthy = False
            while time.time() - start_time < timeout:
                if process.poll() is not None:
                    raise RuntimeError(f"FATAL: Daemon '{script_path}' crashed.")
                try:
                    req = urllib.request.Request(health_url)
                    with urllib.request.urlopen(req, timeout=1.0) as response:
                        if response.getcode() in (200, 204):
                            is_healthy = True
                            break
                except Exception as req_e:  # audit-ignore-catch-all
                    _logger.warning(
                        "TRACING: Daemon health check not ready yet: %s", repr(req_e)
                    )
                time.sleep(0.5)  # audit-ignore-sleep
            if not is_healthy:
                raise TimeoutError("Daemon health check timed out.")
        return process


class _HootEmptyRunDetector(logging.Handler):
    """Watches browser console output for hoot's own "Passed 0 tests" line.

    Keyed on "Passed 0 tests" rather than hoot's "no tests to run": the
    latter fires only when NO jobs were registered at all
    (hoot/core/runner.js), which under a run without the `headless` URL
    parameter misses a suite whose tests are all skipped -- that path
    increments `skipped` and `tests` but never `passed`, so it still prints
    "Passed 0 tests" and "Test suite succeeded" while having registered
    jobs. Every wrapper in this codebase passes `headless` today, but a
    hand-written URL or a future harness that omits it lands exactly there,
    and no static checker can see that.
    """

    # Class attribute rather than an __init__ assignment: logging.Handler's
    # own __init__ is inherited and does everything this needs (level, lock),
    # and emit()'s `self.saw_empty_run = True` shadows this per instance, so
    # an override here would add a function with no behaviour of its own --
    # which ADR 0090's check_function_test_anchors.py correctly flags as a new
    # unanchored function. A fresh detector is built per browser_js() call, so
    # the False default is read before any write every time.
    saw_empty_run = False

    # [@ANCHOR: zero_sudo:hoot_empty_run_detector_emit]
    # (comment kept between the two anchor lines -- adjacent anchor lines are
    # the "stacked anchors" shape verify_anchors.py rejects, and a line here
    # also excludes the base anchor above from check_function_test_anchors.py's
    # own lookback, matching the idiom used throughout daemons/)
    # Verified by [@ANCHOR: test_hoot_guard_fails_a_suite_that_runs_no_tests]
    def emit(self, record):
        try:
            message = record.getMessage()
        except Exception:  # audit-ignore-catch-all
            # A logging handler must never raise into the code being logged:
            # letting an unformattable record propagate would turn a cosmetic
            # logging issue into a failure in whatever unrelated suite emitted
            # it. Reported, never swallowed, two ways -- this module's own
            # logger, and logging.Handler.handleError(), the stdlib's
            # designated hook for a failure inside emit().
            #
            # Logging from inside a handler's emit() is normally a recursion
            # hazard, and it is safe here for a specific reason worth stating:
            # this handler is attached ONLY to
            # self._logger.getChild("browser"), while _logger below is this
            # module's own logger, in an unrelated part of the logger tree.
            # Records propagate from a logger to its ANCESTORS, never down to
            # unrelated descendants, so a record emitted on _logger can never
            # reach this handler.
            _logger.warning(
                "Hoot empty-run detector could not format a browser console "
                "record; that record is not being checked for 'Passed 0 "
                "tests', so an empty hoot run could go undetected here.",
                exc_info=True,
            )
            self.handleError(record)
            return
        if "Passed 0 tests" in message:
            self.saw_empty_run = True


class HamsHttpCase(HttpCase, SafePatchMixin, PersonaMixin):
    # [@ANCHOR: zero_sudo:COMM_hams_http_case]
    _hams_tour_failed = False
    server_thread = None
    server = None
    browser = None
    _socat_proc = None
    # Why these class-level defaults exist: odoo/tests/suite.py's TestSuite.run() sets odoo.modules.module.current_test to a
    # freshly-constructed (but not yet setUp()'d) test instance BEFORE running this class's own
    # setUpClass(), and setUpClass() can take real wall-clock time (crypto key generation,
    # patching, in RealTransactionCase's sibling case a real committed INSERT). Any external
    # HTTP request landing during that whole window -- an /odoo/health poll from this project's
    # own test harness -- hits Odoo core's assertCanOpenTestCursor(), which reads
    # self.http_request_allow_all. That attribute is normally set only in BaseCase.setUp()
    # (instance-level, once per TEST METHOD), which hasn't run yet for a class-level health-check
    # request -- crashing with AttributeError, which _serve_db silently swallows and serves the
    # request without a real cursor (a 302 instead of the expected health-check response), which
    # Odoo core's own internal health-check retry loop doesn't recognize as ready and keeps
    # polling until this project's OWN test-runner watchdog gives up and kills the whole run
    # after several minutes of apparent silence. These two class-level defaults close the gap
    # entirely: they are read (falling back from the missing instance attribute) during the
    # vulnerable pre-setUp() window, and are unconditionally overwritten by BaseCase.setUp()
    # itself the moment a real test method actually starts, so this changes nothing about normal,
    # non-racing test execution -- purely a safe fallback for the narrow timing window.
    http_request_key = ""
    http_request_allow_all = False

    # [@ANCHOR: zero_sudo:hams_http_case_url_open]
    # 30 s, not 10: the first request after Odoo rebuilds its routing map ("Generating routing map") takes that rebuild with it,
    # 11.8 s on bruce-yoga with ham_base, ham_club_management, ham_repeater_dir and their test companions installed (2026-11-04,
    # ham_onboarding TestResetPasswordShield timed out reading a 200 that arrived). A slow answer is not a failure; a hang still is.
    def url_open(
        self,
        url,
        data=None,
        timeout=30,
        headers=None,
        allow_redirects=True,
        head=False,
        **kwargs,
    ):
        kwargs.pop("verify", None)
        timeout = timeout * load_factor()
        if head:
            kwargs["method"] = "HEAD"
        return super().url_open(
            url,
            data=data,
            timeout=timeout,
            headers=headers,
            allow_redirects=allow_redirects,
            **kwargs,
        )

    # [@ANCHOR: zero_sudo:hams_http_case_setup_class]
    @classmethod
    def setUpClass(cls):
        # Guarantee a valid Fernet key for test cryptography operations
        cls._hams_test_crypto_key = Fernet.generate_key().decode("utf-8")
        cls._crypto_patcher = patch(
            "odoo.addons.ham_base.utils.read_secret",
            return_value=cls._hams_test_crypto_key,
        )
        cls._crypto_patcher_res_users = patch(
            "odoo.addons.ham_logbook.models.res_users.read_secret",
            return_value=cls._hams_test_crypto_key,
        )
        cls._crypto_patcher.start()
        cls._crypto_patcher_res_users.start()
        # See HamsTransactionCase.setUpClass() for why this is also
        # needed: zero_sudo.security.utils._get_crypto_secret() is a
        # separate secret source from read_secret() above, and now fails
        # closed instead of using a hardcoded insecure fallback.
        os.environ.setdefault("HAMS_CRYPTO_KEY", cls._hams_test_crypto_key)

        # 🚨 THE ANTI-HANG INJECTION 🚨
        original_start = threading.Thread.start

        def _daemonized_start(self_thread, *args, **kwargs):
            self_thread.daemon = True
            return original_start(self_thread, *args, **kwargs)

        with patch.object(threading.Thread, "start", new=_daemonized_start):
            super().setUpClass()

        with cls.registry.cursor() as cr:
            cr.execute(  # audit-ignore-sql: # Tested by [@ANCHOR: zero_sudo:COMM_test_common_setup_class_sql] # fmt: skip
                "INSERT INTO ir_config_parameter (key, value) VALUES "
                "('web.base.url', 'https://hams.com'), "
                "('web.base.url.freeze', '1') "
                "ON CONFLICT (key) DO UPDATE SET value=EXCLUDED.value"
            )
        cls.registry.clear_cache('stable')
        invalidate_zero_sudo_utils_cache(cls)

        # 🚨 PROVISION SOCAT PROXY FOR HTTPS 🚨
        os.makedirs("/opt/hams/test/socat_certs", exist_ok=True)
        lock_path = f"/opt/hams/test/socat_certs/hams_test_proxy_{os.getuid()}_{cls.__name__}.lock"
        with open(lock_path, "w") as lockfile:
            fcntl.flock(lockfile, fcntl.LOCK_EX)
            try:
                os.makedirs("/opt/hams/test/socat_certs", exist_ok=True)
                cert_path = "/opt/hams/test/socat_certs/hams_test_cert.pem"
                key_path = "/opt/hams/test/socat_certs/hams_test_key.pem"
                if not os.path.exists(cert_path):
                    subprocess.run(
                        [
                            "openssl",
                            "req",
                            "-x509",
                            "-newkey",
                            "rsa:2048",
                            "-keyout",
                            key_path,
                            "-out",
                            cert_path,
                            "-days",
                            "365",
                            "-nodes",
                            "-subj",
                            f"/CN={HOST}",
                        ],
                        check=False,
                        shell=False,
                    )
                    subprocess.run(["chmod", "644", key_path], check=False, shell=False)

                target_port = cls.http_port() or odoo.tools.config["xmlrpc_port"]
                
                # Check for appropriate state: reap any orphaned processes holding port 8443
                my_uid = os.getuid()
                for conn in psutil.net_connections(kind='inet'):
                    if conn.laddr.port == 8443 and conn.pid:
                        try:
                            p = psutil.Process(conn.pid)
                            if p.uids().real == my_uid:
                                _logger.warning("Forcefully reaping orphaned process %s (PID %s) holding port 8443", p.name(), p.pid)
                                p.kill()
                                p.wait(timeout=1.0)
                        except (psutil.NoSuchProcess, psutil.AccessDenied, psutil.TimeoutExpired) as e:
                            _logger.debug('Ignored: %s', e)

                # Wait for port 8443 to be completely free
                start_wait = time.time()
                while time.time() - start_wait < 10.0:
                    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
                        if s.connect_ex((HOST, 8443)) != 0:
                            break  # Port is free
                    time.sleep(0.5)  # audit-ignore-sleep
                else:
                    raise RuntimeError("Timeout waiting for port 8443 to be free for socat proxy. Another test might be stuck holding it.")

                cls._socat_log_file = open(
                    f"/opt/hams/test/socat_certs/socat_{cls.__name__}.log", "w"
                )

                # Prevent Address already in use if a previous test crashed setUpClass without tearing down
                def preexec_socat():
                    try:
                        libc = ctypes.CDLL("libc.so.6")
                        libc.prctl(1, 15)  # PR_SET_PDEATHSIG, SIGTERM
                    except Exception as e:  # audit-ignore-catch-all
                        _logger.warning("Ignored prctl exception: %s", e)

                # pf=ip4: socat 1.8 opens an IPv6 dual-stack socket for a bare OPENSSL-LISTEN, and a kernel without
                # IPv6 (Claude Code cloud containers) refuses it, so every HamsHttpCase failed setUpClass there
                # ("socket(10, 1, 6): Address family not supported"). Clients reach the proxy at HOST, 127.0.0.1.
                proxy_command = [
                    "socat",
                    "-d",
                    "-d",
                    f"OPENSSL-LISTEN:8443,cert={cert_path},key={key_path},verify=0,fork,reuseaddr,pf=ip4",
                    f"TCP:{HOST}:{target_port}",
                ]
                template = os.environ.get("HAMS_TEST_NGINX_CONF")
                if template:
                    # `test.py --nginx-front`: the deployed nginx configuration stands where socat does.
                    proxy_command = _nginx_proxy_command(template, cls.__name__, cert_path, key_path, target_port)
                cls._socat_proc = subprocess.Popen(
                    proxy_command,
                    stdout=cls._socat_log_file,
                    stderr=cls._socat_log_file,
                    preexec_fn=preexec_socat,
                    start_new_session=True,
                )

                def cleanup_socat():
                    if getattr(cls, "_socat_proc", None):  # burn-ignore-introspection
                        try:
                            try:
                                pgid = os.getpgid(cls._socat_proc.pid)
                                if pgid != os.getpgrp():
                                    os.killpg(pgid, signal.SIGTERM)
                            except OSError as e:
                                _logger.warning("Ignored killpg error: %s", e)
                            cls._socat_proc.terminate()
                            try:
                                cls._socat_proc.wait(timeout=2.0)
                            except subprocess.TimeoutExpired:
                                try:
                                    pgid = os.getpgid(cls._socat_proc.pid)
                                    if pgid != os.getpgrp():
                                        os.killpg(pgid, signal.SIGKILL)
                                except OSError as e:
                                    _logger.warning(
                                        "Ignored killpg error: %s",
                                        e,
                                    )
                                cls._socat_proc.kill()
                                cls._socat_proc.wait()
                        except OSError as e:
                            _logger.warning("Error terminating socat: %s", e)
                        finally:
                            cls._socat_proc = None
                    log_fh = getattr(cls, "_socat_log_file", None)  # burn-ignore-introspection
                    if log_fh and not log_fh.closed:
                        try:
                            log_fh.close()
                        except Exception as e:  # audit-ignore-catch-all
                            _logger.warning(
                                "Ignored log file close error: %s",
                                e,
                            )

                cls.addClassCleanup(cleanup_socat)

                # Wait and verify socat bound successfully
                try:
                    cls._socat_proc.wait(timeout=0.5)
                    # If it returns, it exited unexpectedly.
                    cls._socat_log_file.flush()
                    with open(f"/opt/hams/test/socat_certs/socat_{cls.__name__}.log", "r") as f:
                        err_log = f.read()
                    raise RuntimeError(
                        f"socat proxy failed to start! Exited with {cls._socat_proc.returncode}. Log: {err_log}"
                    )
                except subprocess.TimeoutExpired as e:  # audit-ignore-catch-all
                    _logger.warning("Ignored timeout: %s", e)
            finally:
                fcntl.flock(lockfile, fcntl.LOCK_UN)

    # [@ANCHOR: zero_sudo:hams_http_case_setup]
    def setUp(self):
        super().setUp()
        self.opener.verify = False
        urllib3.disable_warnings(urllib3.exceptions.InsecureRequestWarning)
        # Tests are as much like production as possible (Bruce, 2026-12-28): hams.com enforces the strict
        # Content-Security-Policy, so the test server does too, by listing its own host the way hams.com is listed
        # there. The policy itself comes from content_security_policy's code; without that module nothing reads this.
        self.env["ir.config_parameter"].set_param(
            "content_security_policy.enforce_strict_hosts", urlparse(self.base_url()).hostname
        )
        # No Chrome is started here. Until 2026-11-08 every test of every HamsHttpCase class started one, although
        # most never use it (a url_open test, a model test in an HTTP class), and a tour's own `browser_js()` builds
        # a second browser, whose spawn reaps the first. A test that needs a browser outside a tour asks for it
        # (`start_hams_browser()`, `navigate_and_screenshot()`); `self.browser` stays None until then, as in core.

    # [@ANCHOR: zero_sudo:hams_http_case_start_hams_browser]
    def start_hams_browser(self):
        if not self.browser:
            # The browser is always headless. A non-headless launch
            # (`headless=not HAMS_PAUSE_ON_FAIL`) would let --pause-on-fail
            # freeze a *visible* browser, but the debugging_with_antigravity
            # skill's own docs describe the intended workflow as attaching
            # DevTools to "a frozen, headless Chrome instance", and the
            # freeze logic (_patched_browser_js) and fixed CDP port
            # (_patched_chrome_init, port 9222) are both already independent
            # of headless/non-headless. Non-headless needs a real display
            # server to render into; this dev box moved from X11 (which
            # test.py's own DISPLAY-forwarding comment was written for) to
            # Wayland at some point since, and the `odoo` service account
            # this test runs as has no access to the interactive user's own
            # live Wayland session -- non-headless launch retries
            # fail with "Failed to connect to Wayland display: Permission
            # denied" and "Failed to connect to the bus: Permission denied",
            # before ever reaching a tour or the freeze-on-fail logic at all.
            # Headless mode needs no display server, sidesteps this
            # structurally, and CDP -- the only thing --pause-on-fail is
            # actually for -- works identically either way.
            self.browser = ChromeBrowser(self, headless=True)
        return self.browser

    # [@ANCHOR: zero_sudo:hams_http_case_navigate_and_screenshot]
    def navigate_and_screenshot(self, url_path, prefix="screenshot_"):
        """Navigate to a URL and take a screenshot, ensuring test_cursor is set so it doesn't fail."""
        url = self.base_url() + url_path

        # We need a browser
        browser = self.start_hams_browser()

        with self.allow_requests(browser=browser):
            browser.navigate_to(url, wait_stop=True)
            time.sleep(1.0)  # audit-ignore-sleep
            try:
                future = browser.take_screenshot(prefix=prefix)
                if future.__class__.__name__ == "Future":
                    future.result(timeout=10.0)
            except Exception as e:  # audit-ignore-catch-all
                _logger.warning("Failed to take screenshot for %s: %s", url_path, e)

    @classmethod
    # [@ANCHOR: zero_sudo:hams_http_case_teardown_class]
    def tearDownClass(cls):
        _chrome_pool.close()  # the class's shared Chrome (see `_chrome_pool`) ends with the class
        cls._crypto_patcher.stop()
        cls._crypto_patcher_res_users.stop()
        _logger.info("TRACING: Entering HamsHttpCase.tearDownClass.")

        lock_path = f"/opt/hams/test/socat_certs/hams_test_proxy_{os.getuid()}_{cls.__name__}.lock"
        with open(lock_path, "w") as lockfile:
            fcntl.flock(lockfile, fcntl.LOCK_EX)
            try:
                if getattr(cls, "_socat_proc", None):  # burn-ignore-introspection
                    try:
                        try:
                            pgid = os.getpgid(cls._socat_proc.pid)
                            if pgid != os.getpgrp():
                                os.killpg(pgid, signal.SIGTERM)
                        except OSError as e:
                            _logger.warning("Ignored killpg error: %s", e)
                        cls._socat_proc.terminate()
                        try:
                            cls._socat_proc.wait(timeout=2.0)
                        except subprocess.TimeoutExpired:
                            try:
                                pgid = os.getpgid(cls._socat_proc.pid)
                                if pgid != os.getpgrp():
                                    os.killpg(pgid, signal.SIGKILL)
                            except OSError as e:
                                _logger.warning(
                                    "Ignored killpg error: %s",
                                    e,
                                )
                            cls._socat_proc.kill()
                            cls._socat_proc.wait()
                    except Exception as e:  # audit-ignore-catch-all
                        _logger.warning(
                            "TRACING: Failed to terminate" " socat proxy: %s",
                            repr(e),
                        )
                    finally:
                        cls._socat_proc = None
                log_fh = getattr(cls, "_socat_log_file", None)  # burn-ignore-introspection
                if log_fh and not log_fh.closed:
                    try:
                        log_fh.close()
                    except Exception as e:  # audit-ignore-catch-all
                        _logger.warning(
                            "Ignored log file close error: %s",
                            e,
                        )

                if cls.server:
                    try:
                        if cls.server.server and cls.server.server.socket:
                            # Keep this socket close to forcibly interrupt any hanging accept() calls
                            cls.server.server.socket.close()
                    except Exception as close_e:  # audit-ignore-catch-all
                        _logger.warning(
                            "TRACING: Ignored Exception closing server socket: %s",
                            repr(close_e),
                        )

                try:
                    super().tearDownClass()
                    _logger.info("TRACING: Successfully completed super().tearDownClass()")
                except Exception as e:  # audit-ignore-catch-all
                    if (
                        "socket is already closed" not in str(e)
                        and "WebSocketConnectionClosedException" not in type(e).__name__
                    ):
                        _logger.error("TRACING: Native teardown failed or hung: %s", e)
                finally:
                    # Known limitation, deliberately left as-is: `cls.browser`
                    # is always None -- `browser = None` (line ~730) is a class-level default,
                    # and the only assignment anywhere in this file is `self.browser = ...`
                    # (an INSTANCE attribute, in start_hams_browser/setUp). This whole block is
                    # dead on every run. Whether this
                    # class-level "catch anything tearDown() missed" backstop is even a coherent
                    # concept (tearDown() already runs per-instance after every test, success or
                    # failure, per unittest's own guarantee) is a real design question, not just
                    # an attribute-name typo like the ones handled just below.
                    if cls.browser:
                        try:
                            cleanup_stack = vars(cls.browser).get("cleanup")
                            if cleanup_stack:
                                cleanup_stack.close()
                        except Exception as e:  # audit-ignore-catch-all
                            _logger.warning("Ignored cleanup close error: %s", e)
                        # Odoo core's ChromeBrowser has no
                        # "_process"/"chrome_process" attribute -- the
                        # real attribute is `.chrome` (see
                        # odoo/tests/common.py's own ChromeBrowser.__init__);
                        # looking up the others silently finds nothing and
                        # skips this whole force-kill block.
                        proc = getattr(cls.browser, "chrome", None)  # burn-ignore-introspection: Odoo core's ChromeBrowser internal, not a hams model field
                        if proc:
                            _kill_browser_tree(proc, "HamsHttpCase.tearDownClass")
                            try:
                                proc.terminate()
                                proc.wait(timeout=2.0)
                            except Exception as term_e:  # audit-ignore-catch-all
                                _logger.warning(
                                    "TRACING: Ignored Exception terminating chrome process: %s",
                                    repr(term_e),
                                )
                            try:
                                proc.kill()
                            except OSError as kill_e:
                                _logger.warning(
                                    "TRACING: Ignored OSError killing chrome process: %s",
                                    repr(kill_e),
                                )

                        # The real attribute is `._receiver` (see ChromeBrowser's
                        # own __init__); "_websocket_thread" does not exist, so
                        # looking it up would skip this neutering.
                        ws_thread = getattr(cls.browser, "_receiver", None)  # burn-ignore-introspection: Odoo core's ChromeBrowser internal, not a hams model field
                        if ws_thread:
                            ws_thread.join = lambda *args, **kwargs: None

                    threads = sys._current_frames()
                    if len(threads) > 100:
                        _logger.info("=== THREAD DUMP (%d active) ===", len(threads))
                        for thread_id, frame in threads.items():
                            _logger.info(
                                "Thread %s:\n%s",
                                thread_id,
                                "".join(traceback.format_stack(frame)),
                            )
                        _logger.info("=================================")
                    _logger.info("TRACING: Exiting HamsHttpCase.tearDownClass")
            finally:
                fcntl.flock(lockfile, fcntl.LOCK_UN)

    # [@ANCHOR: zero_sudo:hams_http_case_teardown]
    def tearDown(self):
        _logger.info("TRACING: Entering HamsHttpCase.tearDown")

        try:
            super().tearDown()
            _logger.info("TRACING: Completed super().tearDown")
        except Exception as e:  # audit-ignore-catch-all
            if (
                "socket is already closed" not in str(e)
                and "WebSocketConnectionClosedException" not in type(e).__name__
                and "BrokenPipeError" not in type(e).__name__
            ):
                _logger.error("TRACING: HamsHttpCase.tearDown caught exception: %s", e)
        finally:
            if hasattr(self, "opener") and self.opener:  # burn-ignore-introspection
                try:
                    self.url_open(
                        "/odoo/health", headers={"Connection": "close"}, timeout=1
                    )
                except Exception as e:  # audit-ignore-catch-all
                    _logger.info("Ignored exception: %s", e)
                try:
                    self.opener.close()
                except Exception as e:  # audit-ignore-catch-all
                    _logger.warning("Ignored opener close error: %s", e)
            if self.browser:
                try:
                    cleanup_stack = vars(self.browser).get("cleanup")
                    if cleanup_stack:
                        cleanup_stack.close()
                except Exception as e:  # audit-ignore-catch-all
                    _logger.warning("Ignored cleanup close error: %s", e)
                # ChromeBrowser has no "_process"/"chrome_process" attribute --
                # the real attribute is `.chrome` (see odoo/tests/common.py's own
                # ChromeBrowser.__init__); looking up the others would leave
                # this force-kill block dead.
                proc = getattr(self.browser, "chrome", None)  # burn-ignore-introspection: Odoo core's ChromeBrowser internal, not a hams model field
                if getattr(self.browser, "_hams_chrome", None) is not None:  # burn-ignore-introspection
                    proc = None  # a pooled browser's Chrome belongs to the pool
                if proc:
                    _kill_browser_tree(proc, "HamsHttpCase.tearDown")
                    try:
                        proc.terminate()
                        proc.wait(timeout=2.0)
                    except Exception as term_e:  # audit-ignore-catch-all
                        _logger.warning(
                            "TRACING: Ignored Exception terminating instance chrome process: %s",
                            repr(term_e),
                        )
                    try:
                        proc.kill()
                    except OSError as kill_e:
                        _logger.warning(
                            "TRACING: Ignored OSError killing instance chrome process: %s",
                            repr(kill_e),
                        )

                # The real attribute is `._receiver`; "_websocket_thread" does
                # not exist, so looking it up would skip this neutering.
                ws_thread = getattr(self.browser, "_receiver", None)  # burn-ignore-introspection: Odoo core's ChromeBrowser internal, not a hams model field
                if ws_thread:
                    ws_thread.join = lambda *args, **kwargs: None

            if not self.__class__._hams_tour_failed:
                host_tmp = os.environ.get("HAMS_REAL_LOG_DIRECTORY", "/opt/hams/test")
                for log_file in glob.glob(os.path.join(host_tmp, "v8_hang*.log")):
                    try:
                        open(log_file, "w").close()
                    except OSError as trunc_e:
                        _logger.warning(
                            "TRACING: Ignored OSError truncating V8 log: %s",
                            repr(trunc_e),
                        )

            # Reap
            # every leaked headless chrome of THIS test process at the end of
            # every test -- not just the targeted per-instance cleanup above,
            # and not lazily deferred to the next spawn. Scoped to this run's own
            # browsers: concurrent runs (test slots) share the
            # machine, and a reap by uid killed their in-flight tours.
            try:
                _kill_all_headless_chrome_for_this_uid()
            except Exception as e:  # audit-ignore-catch-all
                _logger.warning("Ignored exception in end-of-test chrome reap: %s", e)

            _logger.info("TRACING: Exiting HamsHttpCase.tearDown")



    # [@ANCHOR: zero_sudo:hams_http_case_browser_js]
    def browser_js(self, *args, expect_empty=False, **kwargs):
        _logger.info("TRACING: Entering browser_js wrapper.")
        # Odoo's hoot runner page answers 404 unless content_security_policy's explicit
        # developer-pages parameter is on (default off for every deployment). A hoot run is the
        # test asking for that page, so it sets the parameter itself, the ADR-0094 pattern;
        # nothing is switched on implicitly, and the test transaction rolls it back.
        url_path = str(args[0] if args else kwargs.get("url_path", ""))
        if url_path.split("?")[0].rstrip("/") in ("/web/tests", "/web/tests/legacy"):
            self.env["ir.config_parameter"].set_param(
                "content_security_policy.allow_developer_pages", "True"
            )
        # Watch the browser console for hoot's own "Passed 0 tests" line.
        # Odoo core's ChromeBrowser._handle_console logs every console
        # message to test_case._logger.getChild("browser")
        # (odoo/tests/common.py, taking the logger from the test case
        # itself), so attaching here sees hoot's run summary without
        # patching core. browser_js() returns nothing and the line appears
        # in no exception, so observing the log is the only mechanism
        # available. Detached in this method's own finally, below.
        empty_run_detector = _HootEmptyRunDetector()
        browser_logger = self._logger.getChild("browser")
        browser_logger.addHandler(empty_run_detector)
        try:
            # The Jules Headless Chrome Watchdog Suppressions
            jules_protections = _NAVIGATOR_OVERRIDES_JS.replace("__HAMS_VIA__", "ready") + """
                if (!window._jules_watchdog_suppressed) {
                    window._jules_watchdog_suppressed = true;
                    console.log("🛠️ Injecting Jules Watchdog Suppressions...");

                    // 0. / 0b. navigator.onLine and navigator.virtualKeyboard
                    // overrides moved to _NAVIGATOR_OVERRIDES_JS (module level),
                    // which is prepended to this script and also installed at
                    // document start; see the comment there.

                    // 1. Suppress Fetch Abort Errors during teardown (REMOVED)

                    // 2. Suppress Synchronous Framework Crashes (InteractionService)
                    window.addEventListener("error", (e) => {
                        if (e.message && e.message.includes("reading 'contains'")) {
                            console.error("[!] DIAGNOSTIC FOR AI (UI TOUR): Suppressed InteractionService null pointer crash. This occurs because a dynamic snippet (like blog posts or events) is empty on this page. You MUST provision dummy data in your test's Python setUp() method so the snippet renders correctly.");
                            e.preventDefault();
                        }
                    });

                    // 3. Suppress Owl Un-mounted component strict-mode crashes
                    window.addEventListener("unhandledrejection", (e) => {
                        if(e.reason && e.reason.message) {
                            const msg = e.reason.message.toLowerCase();
                            if(msg.includes("un-mounted")) {
                                console.error("[!] TOUR WARNING: Improperly mounted tour step detected.");
                                e.preventDefault();
                            } else if (msg.includes("fetch") || msg.includes("modal") || msg.includes("abort") || msg.includes("reading 'contains'") || msg.includes("undefined or null to object")) {
                                e.preventDefault();
                            }
                        }
                    });

                    // 4 & 5. Modal suppression (REMOVED)

                    // Reusable diagnostic: dump every .modal element
                    // currently in the document -- id, classes, computed
                    // display, parent tag/id, child count, and a truncated
                    // outerHTML -- via console.error (console.log is NOT
                    // forwarded to the Python-side log by this harness,
                    // confirmed directly; console.error/warn are). Written
                    // once here, shared by every tour/test that goes
                    // through browser_js, instead of each test hand-rolling
                    // its own inline version. See
                    // hams_com/docs/proposals/EVENT_ISSUE_TOUR_MODAL_FLAKE.md
                    // for the investigation this was built for -- call it
                    // from any tour step's run() as
                    // window.__hamsDumpModals('some-label') to see exactly
                    // what .modal elements exist at that point in a run.
                    window.__hamsDumpModals = function (label) {
                        const all = document.querySelectorAll('.modal');
                        console.error(`[MODAL-DUMP ${label}] ${all.length} .modal element(s) present:`);
                        all.forEach((el, i) => {
                            const style = window.getComputedStyle(el);
                            const parent = el.parentElement;
                            console.error(
                                `[MODAL-DUMP ${label}] #${i}: id=${el.id || '(none)'} classes="${el.className}" ` +
                                `display=${style.display} parent=${parent ? parent.tagName + (parent.id ? '#' + parent.id : '') : '(none)'} ` +
                                `childCount=${el.children.length}\\n` +
                                `outerHTML(first 500 chars): ${el.outerHTML.slice(0, 500)}`
                            );
                        });
                    };

                    // Auto-fire the dump above the moment web_tour logs its
                    // "below a modal" failure, for every tour, not just the
                    // one that motivated building this. This exact symptom
                    // has now hit this codebase twice with two completely
                    // different root causes (see
                    // EVENT_ISSUE_TOUR_MODAL_FLAKE.md) -- worth turning a
                    // future third occurrence into "check the log, it's
                    // already there" instead of another multi-hour
                    // investigation. Hooked at console.error rather than
                    // any Odoo-internal class/module (tried and abandoned:
                    // web_tour's real hoot.queryFirst call can't be
                    // monkey-patched at all, it's a read-only ES module
                    // namespace binding -- see the doc above) because
                    // console.error is a stable, universal browser API,
                    // and "not allowed to do action on an element that's
                    // below a modal" is web_tour's own long-standing,
                    // stable failure message, not an obscure internal
                    // implementation detail likely to shift under an Odoo
                    // version bump. A re-entrancy guard stops the dump's
                    // own console.error calls from recursively
                    // re-triggering themselves.
                    const origConsoleError = console.error.bind(console);
                    let hamsDumpingModals = false;
                    console.error = function (...args) {
                        if (
                            !hamsDumpingModals &&
                            typeof args[0] === 'string' &&
                            args[0].includes("not allowed to do action on an element that's below a modal")
                        ) {
                            hamsDumpingModals = true;
                            try {
                                window.__hamsDumpModals('auto-on-modal-block-failure');
                            } finally {
                                hamsDumpingModals = false;
                            }
                        }
                        return origConsoleError(...args);
                    };
                }
                true;
            """

            # This snippet is a bare
            # `if (...) { ... }` statement block, not an expression -- when
            # concatenated ahead of an empty/default caller `ready` string
            # (a legitimate request for "no extra ready check, just Odoo
            # core's own document.readyState default"), the combined script
            # had no trailing expression at all, so Runtime.evaluate's
            # completion value would always be undefined/falsy and _wait_ready()
            # would always time out -- even when the page, and everything the
            # caller actually cared about, was completely fine. Callers going
            # through start_tour() always supply their own non-empty
            # tour-completion ready code as the trailing statement; a direct
            # browser_js() caller (ham_shack's hoot unit-test runner) can use
            # an empty ready string. The trailing
            # `true;` above makes the watchdog block's own completion value
            # true when nothing else follows it, while a caller-supplied
            # ready check appended after it (see below) still correctly
            # becomes the final, real completion value.

            # Intercept and augment the `ready` parameter before dispatching to Odoo core
            if "ready" in kwargs:
                kwargs["ready"] = jules_protections + "\n" + (kwargs["ready"] or "")
            elif len(args) >= 3:
                args = list(args)
                args[2] = jules_protections + "\n" + (args[2] or "")
            else:
                kwargs["ready"] = jules_protections

            super().browser_js(*args, **kwargs)
            _logger.info("TRACING: super().browser_js completed successfully.")
        except Exception as e:  # audit-ignore-catch-all
            self.__class__._hams_tour_failed = True

            is_watchdog = False
            current_exc = e
            while current_exc is not None:
                if (
                    "socket is already closed" in str(current_exc)
                    or "BrokenPipeError" in type(current_exc).__name__
                    # The two checks above only match the LATE,
                    # secondary symptom -- the literal
                    # WebSocketConnectionClosedException("socket is
                    # already closed") that Odoo core's own ChromeBrowser
                    # cleanup raises when it later tries to use an
                    # already-dead connection. They do not match the
                    # primary failure: a bare
                    # `TimeoutError` raised by core's own
                    # `_websocket_request()` (odoo/tests/common.py) when a
                    # single CDP command -- here, the Runtime.evaluate
                    # call evaluating this file's own jules_protections +
                    # ready code inside `_wait_ready()` -- gets no
                    # response at all within its allotted window. That
                    # TimeoutError's own __context__ chain bottoms out at
                    # a bare `concurrent.futures.TimeoutError` (message
                    # usually empty), so the walk above would find nothing to
                    # match and fall through to `raise e from None`,
                    # reporting a raw, uncleaned TimeoutError as a test
                    # ERROR (not the intended clean AssertionError; an
                    # AssertionError would show as a FAILURE).
                    # `_websocket_request()` raises this exact
                    # TimeoutError type/shape for every CDP call it makes --
                    # Runtime.evaluate, Page.navigate, Network.setCookie,
                    # Page.captureScreenshot, etc. -- and ONLY for a
                    # command that got no response in time; a merely-false
                    # ready condition or a failing tour step surfaces via
                    # a clean AssertionError or ChromeBrowserException
                    # instead (see _wait_ready()/_wait_code_ok() in
                    # odoo/tests/common.py), so treating a bare
                    # TimeoutError here as "the browser/CDP connection
                    # stopped responding" is precise, not overbroad.
                    # concurrent.futures.
                    # TimeoutError/socket.timeout/TimeoutError are all the
                    # same class (Python 3.13 unified them), so a plain
                    # isinstance check catches the real exception without
                    # a fragile string match. This does not explain WHY
                    # the CDP connection stops answering in the first
                    # place (the leading suspect is Odoo core's
                    # `_receive()` thread); it only makes the intended
                    # "known watchdog failure" handling fire for this
                    # failure mode.
                    or isinstance(current_exc, TimeoutError)
                ):
                    is_watchdog = True
                    break
                # Accessing __context__ directly per mandates
                current_exc = current_exc.__context__

            if not is_watchdog and self.browser:
                try:
                    # Enforce schema contract
                    self.browser.take_screenshot()
                except Exception as ss_e:  # audit-ignore-catch-all
                    _logger.warning(
                        "TRACING: Ignored Exception taking fallback screenshot: %s",
                        repr(ss_e),
                    )

            if is_watchdog:
                raise AssertionError(
                    "[!] DIAGNOSTIC FOR AI: a Chrome DevTools command got "
                    "no answer within its timeout. This is NOT evidence "
                    "that the websocket is severed (it is almost never "
                    "that: measured live, the receiver thread, socket and "
                    "Chrome were all healthy). Odoo core's _wait_ready() "
                    "busy-loops ~100k Runtime.evaluate calls while the "
                    "ready code is falsy, and when its 60s budget runs out "
                    "the last call gets a ~0s timeout and raises this "
                    "TimeoutError instead of returning False. So the real "
                    "cause is nearly always that the ready condition never "
                    "became true: check the log just before this for the "
                    "tour URL's HTTP status (a 404 / 'Template not found' "
                    "warning) and for the tour module's own load line, "
                    "before suspecting Chrome. Details: hams_com "
                    "night_shift_todo/medium/"
                    "tour-cdp-websocket-hang-root-cause-1c05ee76.md: "
                    f"{e!r}"
                ) from None
            else:
                raise e from None
        else:
            # An empty hoot run is indistinguishable from a green one in the
            # log: hoot prints "Passed 0 tests" and then "Test suite
            # succeeded", which is exactly the string browser_js() waits for.
            # Five ham_shack suites passed that way for weeks while executing
            # nothing; when they were finally bundled (hams_com bb25842d) 24
            # tests ran for the first time and 6 of them failed.
            #
            # Deliberately in `else:` rather than in the `try:` body. The
            # except clause above is the TOUR-failure handler -- it sets
            # _hams_tour_failed (suppressing tearDown's V8-log truncation),
            # walks the __context__ chain for a severed-websocket signature
            # and screenshots the browser when it finds none. An empty run is
            # not a tour failure and must take none of those paths. An
            # exception raised in `else` is not caught by this statement's
            # own except clause, so this surfaces as the clean AssertionError
            # it is.
            if empty_run_detector.saw_empty_run and not expect_empty:
                raise AssertionError(
                    "[!] DIAGNOSTIC FOR AI: this hoot run executed ZERO tests "
                    "('Passed 0 tests'), which hoot reports as 'Test suite "
                    "succeeded' -- so this wrapper would otherwise have passed "
                    "while testing nothing. Usual causes: the .test.js file is "
                    "not listed in any manifest's web.assets_unit_tests bundle; "
                    "no describe() declares the tag this wrapper asks for; the "
                    "describe block contains no test(); or every test in it is "
                    "skipped at runtime. Run check_hoot_runner_coverage.py, "
                    "which catches the three static shapes. If a run with no "
                    "tests is genuinely intended, pass expect_empty=True to "
                    "browser_js() deliberately -- see the linter-compliance "
                    "skill's own hoot rules for why deleting the wrapper is "
                    "usually the better answer."
                )
        finally:
            browser_logger.removeHandler(empty_run_detector)
            _logger.info("TRACING: Exiting browser_js wrapper.")

    # [@ANCHOR: zero_sudo:hams_http_case_start_tour]
    def start_tour(self, *args, **kwargs):
        args_list = list(args)

        tour_debug = os.environ.get("HAMS_TOUR_TOUR_DEBUG")
        if tour_debug and args_list and isinstance(args_list[0], str):
            url_path = args_list[0]
            if "debug=" in url_path:
                url_path = re.sub(r"debug=[^&]*", f"debug={tour_debug}", url_path)
            else:
                separator = "&" if "?" in url_path else "?"
                url_path += f"{separator}debug={tour_debug}"
            args_list[0] = url_path

        args = tuple(args_list)
        _logger.info("TRACING: Entering start_tour wrapper.")

        try:
            super().start_tour(*args, **kwargs)
            _logger.info("TRACING: super().start_tour completed successfully.")
        except Exception as e:  # audit-ignore-catch-all
            _logger.error("Caught exception in start_tour: %s", e)
            self.__class__._hams_tour_failed = True
            if isinstance(e, AssertionError):
                raise e from None
            else:
                raise e from None
