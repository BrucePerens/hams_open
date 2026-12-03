# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
# -*- coding: utf-8 -*-
"""Automatic tickets for unhandled server exceptions (models/exception_fingerprint.py).

The reporter is exercised through its real entry points: ``report_exception`` for the
classification, scrubbing, de-duplication and storm tests, ``/web/dataset/call_kw`` over HTTP for the
ir.http hook, and ``ir.cron._callback`` for the cron hook.
"""
import importlib.util
import json
import logging
import os
import sys
import tempfile
import types
import unittest
from concurrent.futures import ThreadPoolExecutor
from datetime import timedelta

import psycopg2.errors
import werkzeug.exceptions
from odoo import fields, http
from odoo.addons.base.models.ir_qweb import QWebError, QWebErrorInfo
from odoo.exceptions import AccessDenied, AccessError, MissingError, UserError, ValidationError
from odoo.tests.common import tagged
from odoo.tools import mute_logger
from odoo.tools.safe_eval import safe_eval

from odoo.addons.hams_helpdesk.controllers import portal as helpdesk_portal
from odoo.addons.hams_helpdesk.models import daemon_exception
from odoo.addons.hams_helpdesk.models import exception_fingerprint as reporter
from odoo.addons.hams_helpdesk.models import exception_scrub as scrub
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase
from odoo.addons.zero_sudo.tests.real_transaction import RealTransactionCase, count_rows_in_batches

_logger = logging.getLogger(__name__)

LETTERS = "abcdefgh"

SECRET_MESSAGE = (
    "bad value for k6bp@example.com from 203.0.113.9 and 2001:db8::1 password=hunter2 "
    "token=abcdef0123456789abcdef0123456789 callsign K6BP phone 15551234567 "
    "see https://hams.com/x?session_id=zzz&email=a@b.com"
)


def raise_attribute_error(message="boom"):
    """A real raise site, so the innermost frame is this function (an addon frame)."""
    raise AttributeError(message)


def raise_other_attribute_error():
    raise AttributeError("boom")


def raise_type_error(message):
    raise TypeError(message)


def raise_qweb_error():
    try:
        raise_type_error("in a template")
    except TypeError as inner:
        info = QWebErrorInfo("Error while rendering", None, None, None, None, [], "")
        raise QWebError(info) from inner


def raise_chained(message):
    try:
        raise_type_error(message)
    except TypeError as inner:
        raise ValueError("outer") from inner


class FakeClock:
    """Stands in for the ``time`` module inside the reporter only, so the process-wide clock is
    untouched."""

    def __init__(self, now):
        self.now = now

    def monotonic(self):
        return self.now


def drop_leaked_reports(env):
    """Removes the exception rows and tickets other tests, or the harness's own requests, committed.

    A failed request the test harness itself sends (the health poll between tests) is reported on the
    reporter's own cursor and stays in the database, so a test that expects an empty table starts from
    whatever ran before it in the same database. The deletes roll back with the test."""
    env["hams_helpdesk.exception.fingerprint"].search([]).unlink()
    env["hams_helpdesk.ticket"].search([]).unlink()


class ExceptionTicketCase(HamsTransactionCase):
    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        cls.Fingerprint = cls.env["hams_helpdesk.exception.fingerprint"]
        cls.Ticket = cls.env["hams_helpdesk.ticket"]

    def setUp(self):
        super().setUp()
        drop_leaked_reports(self.env)
        # New cursors (the reporter's own) join this test's transaction and roll back with it.
        registry_test_mode = self.enter_registry_test_mode()
        registry_test_mode.__enter__()
        self.addCleanup(registry_test_mode.__exit__, None, None, None)
        # The gate is per-process state; start every test with it empty.
        reporter._GATE.clear()
        reporter._RECENT_WRITES.clear()
        self.addCleanup(reporter._GATE.clear)
        self.addCleanup(reporter._RECENT_WRITES.clear)

    def caught(self, raiser, *args):
        """The exception ``raiser`` raises, with its traceback (assertRaises strips it)."""
        try:
            raiser(*args)
        except Exception as exc:  # audit-ignore-catch-all: Tested by [@ANCHOR: hams_helpdesk:exc_describe]
            _logger.info("provoked %r", exc)
            return exc
        self.fail("nothing was raised")

    def clock(self, now):
        return self.safe_patch_object(reporter, "time", new=FakeClock(now))

    def report(self, exc, source="rpc", **kwargs):
        kwargs.setdefault("logged_in", True)
        kwargs.setdefault("uid", self.env.uid)
        kwargs.setdefault("path", "/web/dataset/call_kw/res.partner.write")
        # The reporter writes through its own environment: push this test's pending writes to the
        # database first, and drop this test's cache afterwards so it reads what the reporter wrote.
        self.env.flush_all()
        written = reporter.report_exception(self.env.registry, exc, source, **kwargs)
        self.env.invalidate_all()
        return written

    def fingerprints(self):
        return self.Fingerprint.search([])


@tagged("post_install", "-at_install", "standard")
class TestExceptionClassification(ExceptionTicketCase):
    # Tests [@ANCHOR: hams_helpdesk:exc_is_expected]
    # Tests [@ANCHOR: hams_helpdesk:exc_report_exception]

    # Tests [@ANCHOR: hams_helpdesk_ir_http_exception_ir_http_exception_report]
    def test_expected_control_flow_is_not_reported(self):
        expected = [
            (werkzeug.exceptions.NotFound(), "http", False),
            (werkzeug.exceptions.Forbidden(), "http", True),
            (werkzeug.exceptions.BadRequest("CSRF token missing"), "http", True),
            (werkzeug.exceptions.HTTPException(response=None), "http", False),
            (UserError("shown to the user"), "rpc", True),
            (ValidationError("shown to the user"), "rpc", True),
            (AccessDenied(), "http", False),
            (AccessError("anonymous probe"), "http", False),
            (AccessError("permission dialog"), "rpc", True),
            (MissingError("deleted record"), "http", True),
            (BrokenPipeError(), "http", True),
            # Spam to an address nobody owns: the gateway retries and gives up.
            (ValueError('No possible route found for incoming message from "X" <x@example.com> to y@hams.com'), "rpc", True),
            (ValueError('No possible route found for incoming message from "X" <x@example.com> to y@hams.com'), "cron", True),
            # A visitor with no valid session opening a login-only page is redirected to the login page.
            (http.SessionExpiredException("Session expired"), "http", False),
            (http.SessionExpiredException("Session expired"), "http", True),
            (http.SessionExpiredException("Session expired"), "rpc", True),
        ]
        for exc, source, logged_in in expected:
            with self.subTest(exc=repr(exc), source=source):
                self.assertFalse(self.report(exc, source, logged_in=logged_in))
        self.assertFalse(self.fingerprints())

    def test_other_value_errors_are_still_reported(self):
        self.assertTrue(self.report(ValueError("No possible route in this other message"), "rpc"))

    def test_bot_probes_are_not_reported_for_anonymous_callers(self):
        exc = self.caught(raise_attribute_error)
        self.assertFalse(self.report(exc, "http", logged_in=False, path="/wp-login.php"))
        self.assertFalse(
            self.report(exc, "http", logged_in=False, path="/x", user_agent="Googlebot/2.1")
        )
        self.assertFalse(self.fingerprints())

    def test_real_failures_are_reported(self):
        reported = [
            (self.caught(raise_attribute_error), "rpc", True),
            (KeyError("k"), "rpc", True),
            (TypeError("bad"), "http", True),
            (psycopg2.errors.UniqueViolation("duplicate key"), "rpc", True),
            # The /community case: a logged-in user's page controller raising AccessError.
            (AccessError("public_directory_view"), "http", True),
            (UserError("a cron job has nobody to show it to"), "cron", True),
        ]
        for index, (exc, source, logged_in) in enumerate(reported):
            with self.subTest(exc=repr(exc)):
                reporter._GATE.clear()
                self.assertTrue(
                    self.report(exc, source, logged_in=logged_in, path=f"/r{LETTERS[index]}/p"),
                    repr(exc),
                )

    def test_anonymous_access_error_on_a_page_is_not_reported(self):
        self.assertFalse(self.report(AccessError("no"), "http", logged_in=False, path="/community"))


@tagged("post_install", "-at_install", "standard")
class TestExceptionScrubbing(ExceptionTicketCase):
    # Tests [@ANCHOR: hams_helpdesk:exc_scrub_text]
    # Tests [@ANCHOR: hams_helpdesk:exc_scrubbed_trace]
    # Tests [@ANCHOR: hams_helpdesk:exc_frame_lines]
    # Tests [@ANCHOR: hams_helpdesk:exc_normalize_route]
    # Tests [@ANCHOR: hams_helpdesk:exc_ticket_body]

    FORBIDDEN = (
        "k6bp@example.com", "203.0.113.9", "2001:db8", "hunter2", "abcdef0123456789",
        "K6BP", "15551234567", "session_id=zzz", "a@b.com", "x?session",
    )

    def assert_clean(self, text):
        for needle in self.FORBIDDEN:
            self.assertNotIn(needle, text)

    # Tests [@ANCHOR: hams_helpdesk:exc_root_cause]
    # Tests [@ANCHOR: hams_helpdesk:exc_raised_in_safe_eval]
    def test_safe_eval_wrapper_is_looked_through(self):
        wrapped = self.caught(safe_eval, "{}['missing']")
        self.assertIsInstance(wrapped, ValueError)
        self.assertIs(type(scrub.root_cause(wrapped)), KeyError)
        type_name, _module, _frame = scrub.describe(wrapped)
        self.assertEqual(type_name, "builtins.KeyError")
        qweb = self.caught(raise_qweb_error)
        self.assertIs(type(scrub.root_cause(qweb)), TypeError)
        plain = self.caught(raise_type_error, "x")
        self.assertIs(scrub.root_cause(plain), plain)

    def test_message_is_scrubbed(self):
        trace = scrub.scrubbed_trace(self.caught(raise_attribute_error, SECRET_MESSAGE))
        self.assert_clean(trace)
        self.assertIn("AttributeError", trace)
        self.assertIn("raise_attribute_error", trace)

    def test_message_of_a_data_carrying_class_is_withheld(self):
        trace = scrub.scrubbed_trace(KeyError("k6bp@example.com"))
        self.assert_clean(trace)
        self.assertIn("<message withheld>", trace)
        pg_error = psycopg2.errors.UniqueViolation("Key (email)=(k6bp@example.com) already exists.")
        self.assert_clean(scrub.scrubbed_trace(pg_error))

    def test_chained_cause_is_included_and_scrubbed(self):
        trace = scrub.scrubbed_trace(self.caught(raise_chained, SECRET_MESSAGE))
        self.assert_clean(trace)
        self.assertIn("ValueError", trace)
        self.assertIn("TypeError: bad value for <email>", trace)
        self.assertIn("raise_type_error", trace)

    def test_source_line_secrets_are_scrubbed_in_every_shape(self):
        # Tests [@ANCHOR: hams_helpdesk:exc_scrub_text]
        cases = (
            ("api_key = 'sk-live-abc123'", "sk-live-abc123"),
            ('{"secret":"abc123"}', "abc123"),
            ("client_secret=abc123", "abc123"),
            ("refresh_token=abc123", "abc123"),
            ("access_token=abc123", "abc123"),
            ("db_password: abc123", "abc123"),
            ("SECRET_KEY=abc123", "abc123"),
            ("AWS_SECRET_ACCESS_KEY=AKIAabc123", "AKIAabc123"),
            ("id_token=abc123", "abc123"),
            ("postgres://user:pw0rd9@dbhost/db", "pw0rd9"),
            ("amqp://guest:pw0rd9@mq.example.org:5672/", "pw0rd9"),
            ("redis://:pw0rd9@cache:6379/0", "pw0rd9"),
            ("Authorization: Basic dXNlcjpwdw==", "dXNlcjpwdw"),
            ('"Authorization": "Bearer abc123.def"', "abc123"),
            ('password="two words here" next', "words"),
            ("db_password='correct horse battery' x", "horse"),
            ('{"secret": "a b c"}', "b c"),
            ('token="unterminated value', "unterminated"),
            ('{"password": "ab\\"cd efg"}', "efg"),
            ("{'password': 'it\\'s a secret'}", "a secret"),
        )
        for text, secret in cases:
            self.assertNotIn(secret, scrub.scrub_text(text, strict=False), text)
        for harmless in ("inside=1", "side=left", "decided: yes", "x = compute(y)"):
            self.assertEqual(scrub.scrub_text(harmless, strict=False), harmless)

    def test_a_secret_or_address_across_the_cut_is_scrubbed_before_it_is_cut(self):
        # Tests [@ANCHOR: hams_helpdesk:exc_daemon_tail]
        # Tests [@ANCHOR: hams_helpdesk:exc_frame_lines]
        line = "x" * 150 + " user=alice@example.com key Zk3Jq9XaaaaaaaaaaaaaaaaaaaaZZZ"
        tail = scrub.scrub_daemon_tail(line)
        self.assertLessEqual(len(tail), scrub.DAEMON_TAIL_LINE_LIMIT)
        for fragment in ("alic", "@exa", "Zk3Jq9"):
            self.assertNotIn(fragment, tail)

        source = "x" * 150 + " = 'alice@example.com'"
        exc = self.caught(raise_type_error, "x")
        self.safe_patch_object(scrub.linecache, "getline", lambda *_args, **_kwargs: source + "\n")
        lines = scrub._frame_lines(exc)
        for text in lines:
            self.assertNotIn("alic", text)
            self.assertNotIn("@exa", text)

    def test_route_drops_query_string_and_variable_parts(self):
        self.assertEqual(
            scrub.normalize_route("/community/k6bp?email=a@b.com&token=zzz", "/community/<string:slug>"),
            "/community/<string:slug>",
        )
        self.assertEqual(scrub.normalize_route("/some/page-12345/slug?x=1"), "/some/<x>/slug")
        self.assertEqual(
            scrub.normalize_route("/web/dataset/call_kw/res.partner.write?x=1", "/web/dataset/call_kw/<path:path>"),
            "/web/dataset/call_kw/res.partner.write",
        )

    def test_ticket_and_row_hold_nothing_forbidden(self):
        exc = self.caught(raise_attribute_error, SECRET_MESSAGE)
        self.assertTrue(
            self.report(exc, "http", path="/community/k6bp?email=a@b.com", rule="/community/<string:slug>")
        )
        record = self.fingerprints()
        ticket = record.ticket_id
        stored = " ".join(
            str(value)
            for value in (
                record.samples_json, record.route, record.frame, ticket.name, ticket.description,
                ticket.partner_id.id, ticket.callsign,
            )
        )
        self.assert_clean(stored)
        self.assertFalse(ticket.partner_id)
        self.assertEqual(json.loads(record.samples_json)[0]["uid"], self.env.uid)
        self.assertEqual(record.route, "/community/<string:slug>")
        self.assertIn("raise_attribute_error", ticket.description)


@tagged("post_install", "-at_install", "standard")
class TestExceptionDedupAndStorm(ExceptionTicketCase):
    # Tests [@ANCHOR: hams_helpdesk:exc_admit]
    # Tests [@ANCHOR: hams_helpdesk:exc_settle]
    # Tests [@ANCHOR: hams_helpdesk:exc_fingerprint]
    # Tests [@ANCHOR: hams_helpdesk:exc_describe]
    # Tests [@ANCHOR: hams_helpdesk:exc_record_occurrence]
    # Tests [@ANCHOR: hams_helpdesk:exc_sync_ticket]
    # Tests [@ANCHOR: hams_helpdesk:exc_write_report]
    # Tests [@ANCHOR: hams_helpdesk:exc_service_env]

    def test_same_failure_is_one_row_and_one_ticket(self):
        exc = self.caught(raise_attribute_error)
        self.assertTrue(self.report(exc))
        record = self.fingerprints()
        self.assertEqual(len(record), 1)
        self.assertEqual(record.occurrence_count, 1)
        self.assertEqual(record.ticket_id.ticket_type, "server_exception")
        self.assertEqual(record.module, "hams_helpdesk")
        self.assertIn("test_exception_tickets:", record.frame)
        self.assertFalse(self.report(exc), "second hit within the minute must not write")
        self.assertEqual(self.fingerprints().occurrence_count, 1)

    def test_different_frame_or_route_is_a_different_fingerprint(self):
        self.assertTrue(self.report(self.caught(raise_attribute_error)))
        self.assertTrue(self.report(self.caught(raise_other_attribute_error)))
        self.assertTrue(self.report(self.caught(raise_attribute_error), path="/web/dataset/call_kw/res.partner.read"))
        self.assertEqual(len(self.fingerprints()), 3)

    def test_storm_writes_once_then_folds_the_count_into_the_next_write(self):
        exc = self.caught(raise_attribute_error)
        self.clock(1000.0)
        writes = sum(1 for _ in range(10000) if self.report(exc))
        self.assertEqual(writes, 1)
        record = self.fingerprints()
        self.assertEqual(record.occurrence_count, 1)
        self.assertEqual(len(self.Ticket.search([("ticket_type", "=", "server_exception")])), 1)
        # A minute later, in this process and in the database: one more write carries all 9,999
        # refused hits plus this one.
        record.last_written_at = fields.Datetime.now() - reporter.timedelta(seconds=120)
        reporter.time.now = 1061.0
        self.assertTrue(self.report(exc))
        self.assertEqual(self.fingerprints().occurrence_count, 10001)

    def test_release_marker_is_a_string(self):
        self.assertIsInstance(self.Fingerprint._release_marker(), str)

    def test_another_worker_that_wrote_a_moment_ago_wins(self):
        exc = self.caught(raise_attribute_error)
        self.clock(1000.0)
        self.assertTrue(self.report(exc))
        # This process's gate is open again, but the row says another worker just wrote it.
        reporter.time.now = 2000.0
        self.assertFalse(self.report(exc))
        self.assertEqual(self.fingerprints().occurrence_count, 1)

    def test_process_wide_cap(self):
        self.clock(1000.0)
        self.safe_patch_object(reporter, "GLOBAL_WRITES_PER_MINUTE", new=3)
        results = [self.report(KeyError("k"), path=f"/r{LETTERS[index]}/p") for index in range(6)]
        self.assertEqual(results.count(True), 3)

    def test_new_ticket_cap_keeps_counting_without_a_ticket(self):
        exc = self.caught(raise_attribute_error)
        self.safe_patch_object(reporter, "NEW_TICKETS_PER_HOUR", new=0)
        self.assertTrue(self.report(exc))
        record = self.fingerprints()
        self.assertEqual(record.occurrence_count, 1)
        self.assertFalse(record.ticket_id)


@tagged("post_install", "-at_install", "standard")
class TestExceptionNeverRaises(ExceptionTicketCase):
    # Tests [@ANCHOR: hams_helpdesk:exc_report_exception]

    def test_writer_failure_is_swallowed_and_logged(self):
        exc = self.caught(raise_attribute_error)
        self.safe_patch_object(reporter, "_write_report", side_effect=RuntimeError("db is gone"))
        with self.assertLogs("hams_helpdesk.exception_reporter", level="ERROR") as logs:
            self.assertFalse(self.report(exc))
        self.assertIn("db is gone", logs.output[0])

    # Tests [@ANCHOR: hams_helpdesk_models_exception_fingerprint_reentry_state]
    def test_the_reentry_flag_is_per_thread_and_cleared_after_each_report(self):
        self.assertFalse(reporter._STATE.active, "no report is being written at the start of a test")
        exc = self.caught(raise_attribute_error)
        self.assertTrue(self.report(exc))
        self.assertFalse(reporter._STATE.active, "the flag is cleared once the report is written")
        reporter._STATE.active = True
        self.addCleanup(setattr, reporter._STATE, "active", False)
        with ThreadPoolExecutor(max_workers=1) as pool:
            seen = pool.submit(lambda: reporter._STATE.active).result(timeout=10)
        self.assertFalse(seen, "another thread does not see this thread's flag")
        self.assertFalse(self.report(exc), "a report asked for while one is being written on this thread is refused")

    def test_a_failure_in_the_writer_is_not_reported_again(self):
        exc = self.caught(raise_attribute_error)
        calls = []

        def failing_writer(registry, data, folded):
            calls.append(1)
            # The writer itself hits an unhandled exception and "reports" it: must be refused.
            self.assertFalse(self.report(KeyError("nested"), path="/nested"))
            raise RuntimeError("writer broke")

        self.safe_patch_object(reporter, "_write_report", side_effect=failing_writer)
        with self.assertLogs("hams_helpdesk.exception_reporter", level="ERROR"):
            self.assertFalse(self.report(exc))
        self.assertEqual(len(calls), 1)
        self.assertFalse(self.fingerprints())

    def test_a_missing_service_account_does_not_raise(self):
        exc = self.caught(raise_attribute_error)
        self.safe_patch_object(reporter, "SERVICE_XMLID", new="hams_helpdesk.no_such_service_account")
        with self.assertLogs("hams_helpdesk.exception_reporter", level="ERROR"):
            self.assertFalse(self.report(exc))


@tagged("post_install", "-at_install", "standard")
class TestExceptionWriterUnderReadOnlyTestCursor(ExceptionTicketCase):
    # Tests [@ANCHOR: hams_helpdesk:exc_write_report]

    def test_a_read_only_test_cursor_means_no_write_and_no_error_log(self):
        # Odoo refuses to open a read/write test cursor above a read-only one with a plain Exception; the
        # reporter used to log that as an ERROR traceback, which the test harness charged to the module
        # under test (ham_club_management). The write is skipped quietly.
        exc = self.caught(raise_attribute_error)
        readonly_cursor = types.SimpleNamespace(readonly=True, _savepoint=object())
        self.safe_patch_object(sys.modules["odoo.tests.test_cursor"].TestCursor, "_cursors_stack", new=[readonly_cursor])
        with self.assertNoLogs("hams_helpdesk.exception_reporter", level="ERROR"):
            self.assertFalse(self.report(exc))
        self.assertFalse(self.fingerprints())

    def test_importing_the_reporter_never_imports_the_test_framework(self):
        # Production logs "Importing test framework" (ERROR, with a stack) when business code imports odoo.tests.
        source = open(reporter.__file__, encoding="utf-8").read()
        self.assertNotRegex(source, r"(?m)^\s*(from|import)\s+odoo\.tests")
        self.assertNotIn("_TestCursor", source)

    def test_a_read_write_test_cursor_still_writes(self):
        exc = self.caught(raise_attribute_error)
        read_write_cursor = types.SimpleNamespace(readonly=False, _savepoint=object())
        self.safe_patch_object(sys.modules["odoo.tests.test_cursor"].TestCursor, "_cursors_stack", new=[read_write_cursor])
        self.assertTrue(self.report(exc))


@tagged("post_install", "-at_install", "standard")
class TestExceptionWriterIsolation(ExceptionTicketCase):
    # Tests [@ANCHOR: hams_helpdesk:exc_without_request]
    # Tests [@ANCHOR: hams_helpdesk:exc_write_report]

    def test_the_writer_does_not_see_the_request_being_reported(self):
        seen = []
        original = reporter._service_env

        def spy(cr):
            seen.append(bool(http.request))
            return original(cr)

        self.safe_patch_object(reporter, "_service_env", new=spy)
        fake_request = object()
        http._request_stack.push(fake_request)
        self.addCleanup(http._request_stack.pop)
        self.assertTrue(self.report(self.caught(raise_attribute_error)))
        self.assertEqual(seen, [False], "the writer must run as a cron job would, with no request")
        self.assertIs(http.request._get_current_object(), fake_request, "the request is put back")

    def test_a_failure_to_write_is_logged_with_its_traceback(self):
        def broken(cr):
            raise ValueError("Expected singleton: res.users()")

        self.safe_patch_object(reporter, "_service_env", new=broken)
        with self.assertLogs("hams_helpdesk.exception_reporter", level="ERROR") as logs:
            self.assertFalse(self.report(self.caught(raise_attribute_error)))
        self.assertIsNotNone(logs.records[0].exc_info, "the traceback shows which line failed")


@tagged("post_install", "-at_install", "standard")
class TestExceptionPaging(ExceptionTicketCase):
    """A burst of new exception tickets pages the on-duty admin once, not once per ticket."""

    # Tests [@ANCHOR: hams_helpdesk:exc_notification_state]
    # Tests [@ANCHOR: hams_helpdesk:exc_sync_ticket]

    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        cls.on_duty = cls.env["res.users"].create(
            {
                "name": "Exception On Duty",
                "login": "exception_on_duty",
                "email": "on_duty@example.com",
                "group_ids": [(6, 0, [cls.env.ref("hams_helpdesk.group_helpdesk_user").id])],
            }
        )

    def setUp(self):
        super().setUp()
        on_duty = self.on_duty
        self.safe_patch_object(
            type(self.env["calendar.event"]), "get_current_on_duty_admin", lambda self: on_duty, create=True
        )
        self.toasts = []

        def sendone(bus, target, notification_type, message):
            self.toasts.append(notification_type)

        self.safe_patch_object(type(self.env["bus.bus"]), "_sendone", sendone, create=True)

    def open_ticket(self, index):
        """A new fingerprint (a different route) and its ticket."""
        exc = self.caught(raise_attribute_error)
        self.assertTrue(self.report(exc, "http", path=f"/page{LETTERS[index]}"))
        return self.fingerprints().filtered(lambda row: row.route.endswith(f"page{LETTERS[index]}")).ticket_id

    def assignment_messages(self, tickets):
        return tickets.message_ids.filtered(lambda m: (m.subject or "").startswith("Ticket Assigned"))

    def native_assignment_mails(self, tickets):
        return tickets.message_ids.filtered(lambda m: (m.subject or "").startswith("You have been assigned"))

    def test_the_first_ticket_pages_once_with_one_email_and_one_toast(self):
        ticket = self.open_ticket(0)
        self.assertEqual(ticket.user_id, self.on_duty)
        self.assertEqual(len(self.assignment_messages(ticket)), 1)
        self.assertFalse(self.native_assignment_mails(ticket), "Odoo's own assignment email repeats it")
        self.assertEqual(self.toasts, ["simple_notification"])
        self.assertTrue(self.Fingerprint.search([("ticket_id", "=", ticket.id)]).notified_at)

    def test_tickets_in_the_window_are_assigned_but_silent(self):
        first = self.open_ticket(0)
        later = self.open_ticket(1) | self.open_ticket(2)
        self.assertEqual(later.user_id, self.on_duty)
        self.assertFalse(self.assignment_messages(later))
        self.assertFalse(self.native_assignment_mails(later))
        self.assertEqual(len(self.assignment_messages(first)), 1)
        self.assertEqual(len(self.toasts), 1)
        self.assertFalse(self.Fingerprint.search([("ticket_id", "in", later.ids)]).mapped("notified_at")[0])

    def test_after_the_window_the_next_ticket_pages_and_counts_the_silent_ones(self):
        paged_ticket = self.open_ticket(0)
        self.open_ticket(1)
        self.open_ticket(2)
        paged = self.Fingerprint.search([("notified_at", "!=", False)])
        paged.notified_at = fields.Datetime.now() - reporter.NOTIFY_WINDOW - timedelta(minutes=1)
        # The silent ones are the tickets created after the page: the paged ticket itself is older than it.
        self.env.cr.execute(
            "UPDATE hams_helpdesk_ticket SET create_date = %s WHERE id = %s",
            (paged.notified_at - timedelta(minutes=1), paged_ticket.id),
        )
        paged_ticket.invalidate_recordset(["create_date"])
        fourth = self.open_ticket(3)
        messages = self.assignment_messages(fourth)
        self.assertEqual(len(messages), 1)
        self.assertIn("2 other server exception tickets", messages.body)
        self.assertEqual(len(self.toasts), 2)

    def test_an_unassigned_ticket_pages_nobody_and_does_not_open_the_quiet_window(self):
        on_duty = self.on_duty
        holder = {"user": False}
        self.safe_patch_object(
            type(self.env["calendar.event"]), "get_current_on_duty_admin", lambda self: holder["user"], create=True
        )
        first = self.open_ticket(0)
        self.assertFalse(first.user_id)
        self.assertFalse(self.Fingerprint.search([("ticket_id", "=", first.id)]).notified_at)
        holder["user"] = on_duty
        second = self.open_ticket(1)
        self.assertEqual(second.user_id, on_duty)
        self.assertEqual(len(self.assignment_messages(second)), 1)
        self.assertTrue(self.Fingerprint.search([("ticket_id", "=", second.id)]).notified_at)

    def test_a_ticket_that_stays_quiet_does_not_move_the_window(self):
        self.open_ticket(0)
        first_page = self.Fingerprint.search([("notified_at", "!=", False)]).notified_at
        self.open_ticket(1)
        self.assertEqual(self.Fingerprint.search([("notified_at", "!=", False)]).notified_at, first_page)


@tagged("post_install", "-at_install", "standard")
class TestExceptionReopen(ExceptionTicketCase):
    # Tests [@ANCHOR: hams_helpdesk:exc_release_marker]

    def setUp(self):
        super().setUp()
        self.marker = {"value": "A"}
        self.safe_patch_object(
            type(self.Fingerprint), "_release_marker", side_effect=lambda *args: self.marker["value"]
        )

    def occur_again(self, exc, marker):
        self.fingerprints().last_written_at = fields.Datetime.now() - reporter.timedelta(seconds=120)
        reporter._GATE.clear()
        self.marker["value"] = marker
        return self.report(exc)

    def test_closed_ticket_reopens_only_after_a_release(self):
        exc = self.caught(raise_attribute_error)
        self.assertTrue(self.report(exc))
        ticket = self.fingerprints().ticket_id
        ticket.write({"stage": "closed"})
        # Same release: counted, but left closed.
        self.assertTrue(self.occur_again(exc, "A"))
        self.assertEqual(ticket.stage, "closed")
        self.assertEqual(self.fingerprints().occurrence_count, 2)
        # After a release: reopened, with a note, and still the one ticket.
        self.assertTrue(self.occur_again(exc, "B"))
        self.assertEqual(ticket.stage, "new")
        self.assertEqual(len(self.Ticket.search([("ticket_type", "=", "server_exception")])), 1)
        self.assertIn("reopened", ticket.message_ids[0].body)


@tagged("post_install", "-at_install", "standard")
class TestExceptionQuietPeriodReopen(ExceptionTicketCase):
    """A closed ticket reopens on a release, after a quiet day, and always for a daemon / unit failure."""

    # Tests [@ANCHOR: hams_helpdesk:exc_reopen_reason]
    # Tests [@ANCHOR: hams_helpdesk:exc_announce_reopen]

    def setUp(self):
        super().setUp()
        self.marker = {"value": "A"}
        self.safe_patch_object(
            type(self.Fingerprint), "_release_marker", side_effect=lambda *args: self.marker["value"]
        )

    def occur_again(self, exc, last_seen_hours_ago=0):
        row = self.fingerprints()
        row.last_written_at = fields.Datetime.now() - reporter.timedelta(seconds=120)
        if last_seen_hours_ago:
            row.last_seen = fields.Datetime.now() - reporter.timedelta(hours=last_seen_hours_ago)
        reporter._GATE.clear()
        return self.report(exc)

    def test_same_release_within_a_day_stays_closed_and_a_day_later_reopens(self):
        exc = self.caught(raise_attribute_error)
        self.assertTrue(self.report(exc))
        ticket = self.fingerprints().ticket_id
        ticket.write({"stage": "resolved"})
        self.assertTrue(self.occur_again(exc, last_seen_hours_ago=23))
        self.assertEqual(ticket.stage, "resolved")
        self.assertTrue(self.occur_again(exc, last_seen_hours_ago=25))
        self.assertEqual(ticket.stage, "new")
        self.assertIn("quiet period", ticket.message_ids[0].body)
        self.assertIn("reopened automatically", ticket.message_ids[0].body)

    def test_a_ticket_retired_automatically_reopens_when_the_failure_comes_back(self):
        # Tests [@ANCHOR: hams_helpdesk:triage_retire_stale]
        exc = self.caught(raise_attribute_error)
        self.assertTrue(self.report(exc))
        row = self.fingerprints()
        ticket = row.ticket_id
        row.last_seen = fields.Datetime.now() - reporter.timedelta(hours=8)
        self.assertEqual(self.env["hams_helpdesk.ticket"]._triage_sweep_stale(), 1)
        self.assertEqual(ticket.stage, "resolved")
        self.assertTrue(self.occur_again(exc, last_seen_hours_ago=8))
        self.assertEqual(ticket.stage, "new")
        self.assertIn("resolved automatically", ticket.message_ids[0].body)
        self.assertEqual(ticket.notify_state, "sent")

    def test_release_rule_is_unchanged(self):
        exc = self.caught(raise_attribute_error)
        self.assertTrue(self.report(exc))
        ticket = self.fingerprints().ticket_id
        ticket.write({"stage": "closed"})
        self.marker["value"] = "B"
        self.assertTrue(self.occur_again(exc))
        self.assertEqual(ticket.stage, "new")
        self.assertIn("after a release", ticket.message_ids[0].body)

    # Tests [@ANCHOR: hams_helpdesk_daemon_exception_exception_fingerprint_daemon]
    def test_a_daemon_failure_always_reopens(self):
        uid = self.env["zero_sudo.security.utils"]._get_service_uid("hams_helpdesk.user_exception_reporter_service")
        service = self.Fingerprint.with_user(uid)
        self.env.flush_all()
        service.report_daemon_failure("adif-processor.service", "unit_failed", "exit-code", "x")
        self.env.invalidate_all()
        row = self.fingerprints()
        ticket = row.ticket_id
        ticket.write({"stage": "closed"})
        row.last_written_at = fields.Datetime.now() - reporter.timedelta(seconds=120)
        reporter._GATE.clear()
        self.env.flush_all()
        service.report_daemon_failure("adif-processor.service", "unit_failed", "exit-code", "x")
        self.env.invalidate_all()
        self.assertEqual(ticket.stage, "new")
        self.assertIn("unit failed again", ticket.message_ids[0].body)

    def age_ticket(self, ticket, hours=25):
        """Makes the ticket's last change `hours` old: the reopen pages only a ticket resolved a day or more ago."""
        self.env.flush_all()
        self.env.cr.execute(
            "UPDATE hams_helpdesk_ticket SET write_date = write_date - %s * interval '1 hour' WHERE id = %s",
            (hours, ticket.id),
        )
        ticket.invalidate_recordset(["write_date"])

    # Tests [@ANCHOR: hams_helpdesk:exc_announce_reopen]
    def test_a_reopen_of_a_ticket_resolved_less_than_a_day_ago_is_a_plain_note(self):
        exc = self.caught(raise_attribute_error)
        self.assertTrue(self.report(exc))
        row = self.fingerprints()
        ticket = row.ticket_id
        ticket.user_id = self.env.user
        row.notified_at = False
        ticket.write({"stage": "closed"})
        self.marker["value"] = "B"
        self.assertTrue(self.occur_again(exc))
        self.assertEqual(ticket.stage, "new")
        self.assertIn("reopened", ticket.message_ids[0].body)
        self.assertFalse(ticket.message_ids[0].partner_ids)
        self.assertFalse(self.fingerprints().notified_at)

    def test_a_reopen_pages_the_assignee_once_inside_the_window(self):
        exc = self.caught(raise_attribute_error)
        self.assertTrue(self.report(exc))
        row = self.fingerprints()
        ticket = row.ticket_id
        ticket.user_id = self.env.user
        row.notified_at = False
        ticket.write({"stage": "closed"})
        self.age_ticket(ticket)
        self.marker["value"] = "B"
        self.assertTrue(self.occur_again(exc))
        self.assertTrue(self.fingerprints().notified_at)
        self.assertIn(self.env.user.partner_id, ticket.message_ids[0].partner_ids)
        # A second reopen inside NOTIFY_WINDOW is a plain note.
        ticket.write({"stage": "closed"})
        self.marker["value"] = "C"
        self.assertTrue(self.occur_again(exc))
        self.assertFalse(ticket.message_ids[0].partner_ids)

    # Tests [@ANCHOR: hams_helpdesk:exc_announce_reopen]
    def test_a_counted_recurrence_on_a_long_resolved_ticket_does_not_make_the_next_reopen_quiet(self):
        # The ticket was resolved 3 days ago; the failure kept recurring on the same release (counted, the ticket's description is
        # refreshed, so its write_date is new). A new release then reopens it: that is a page, not a "resolved a moment ago" note.
        exc = self.caught(raise_attribute_error)
        self.assertTrue(self.report(exc))
        row = self.fingerprints()
        ticket = row.ticket_id
        ticket.user_id = self.env.user
        row.notified_at = False
        ticket.write({"stage": "closed"})
        self.age_ticket(ticket, hours=72)
        self.assertTrue(self.occur_again(exc))
        self.assertEqual(ticket.stage, "closed")
        self.marker["value"] = "B"
        self.assertTrue(self.occur_again(exc))
        self.assertEqual(ticket.stage, "new")
        self.assertIn(self.env.user.partner_id, ticket.message_ids[0].partner_ids)

    def test_the_silent_count_after_a_reopen_page_counts_only_tickets_opened_after_it(self):
        # Tests [@ANCHOR: hams_helpdesk:exc_notification_state]
        model = self.Fingerprint
        exc = self.caught(raise_attribute_error)
        self.assertTrue(self.report(exc))
        old = self.fingerprints()
        old_ticket = old.ticket_id
        uid = self.env["zero_sudo.security.utils"]._get_service_uid("hams_helpdesk.user_exception_reporter_service")
        self.env.flush_all()
        self.Fingerprint.with_user(uid).report_daemon_failure("adif-processor.service", "unit_failed", "exit-code", "x")
        self.env.invalidate_all()
        newer = self.Fingerprint.search([("id", "!=", old.id)], limit=1).ticket_id
        self.assertTrue(newer)
        # A reopen page recorded on the OLD ticket's row, after the newer ticket was opened and paged.
        later = fields.Datetime.now() + timedelta(hours=2)
        old.notified_at = later
        self.assertGreater(newer.id, old_ticket.id)
        quiet, silent = model._notification_state(later + timedelta(days=1))
        self.assertFalse(quiet)
        self.assertEqual(silent, 0, "the newer ticket was opened before the page, not silently after it")


@tagged("post_install", "-at_install", "standard")
class TestExceptionTicketAccess(ExceptionTicketCase):
    # Tests [@ANCHOR: hams_helpdesk:exc_fingerprint_list]

    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        cls.portal_user = cls.env["res.users"].create(
            {
                "name": "Exception Portal",
                "login": "exception_portal",
                "group_ids": [(6, 0, [cls.env.ref("base.group_portal").id])],
            }
        )
        cls.staff = cls.env["res.users"].create(
            {
                "name": "Exception Staff",
                "login": "exception_staff",
                "group_ids": [(6, 0, [cls.env.ref("hams_helpdesk.group_helpdesk_user").id])],
            }
        )

    def test_staff_see_it_and_portal_cannot(self):
        self.assertTrue(self.report(self.caught(raise_attribute_error)))
        ticket = self.fingerprints().ticket_id
        self.assertEqual(ticket.ticket_type, "server_exception")
        as_staff = ticket.with_user(self.staff)
        self.assertEqual(as_staff.read(["ticket_type"])[0]["ticket_type"], "server_exception")
        rows = self.Fingerprint.with_user(self.staff).search([])
        self.assertEqual(rows.occurrence_count, 1)
        portal_tickets = self.Ticket.with_user(self.portal_user).search([("id", "=", ticket.id)])
        self.assertFalse(portal_tickets)
        with self.assertRaises(AccessError):
            self.Fingerprint.with_user(self.portal_user).search([])

    def test_staff_list_shows_rows_whose_ticket_is_assigned_to_someone_else(self):
        self.assertTrue(self.report(self.caught(raise_attribute_error)))
        record = self.fingerprints()
        other = self.env["res.users"].create({"name": "Other Staff", "login": "exception_other_staff"})
        record.ticket_id.write({"user_id": other.id})
        self.env.flush_all()
        self.env.invalidate_all()
        specification = {
            "name": {},
            "occurrence_count": {},
            "ticket_stage": {},
            "ticket_id": {"fields": {"display_name": {}}},
        }
        result = self.Fingerprint.with_user(self.staff).web_search_read([], specification)
        self.assertEqual(result["length"], 1)
        self.assertEqual(result["records"][0]["occurrence_count"], 1)

    def test_portal_cannot_choose_the_category(self):
        self.assertIn("server_exception", helpdesk_portal._PORTAL_EXCLUDED_TICKET_TYPES)

    def test_external_ai_triage_account_can_see_it(self):
        self.assertTrue(self.report(self.caught(raise_attribute_error)))
        ticket = self.fingerprints().ticket_id
        triage = self.env["zero_sudo.security.utils"]._get_service_env("hams_helpdesk.user_ai_triage_service")
        self.assertTrue(triage["hams_helpdesk.ticket"].search([("id", "=", ticket.id)]))

    def test_service_account_cannot_touch_other_tickets(self):
        service = self.env["zero_sudo.security.utils"]._get_service_env(reporter.SERVICE_XMLID)
        general = self.Ticket.create({"name": "A member's ticket", "ticket_type": "general"})
        self.assertFalse(service["hams_helpdesk.ticket"].search([("id", "=", general.id)]))
        with self.assertRaises(AccessError):
            service["hams_helpdesk.ticket"].create({"name": "Forged", "ticket_type": "general"})


@tagged("post_install", "-at_install", "standard")
class TestMailFailureReports(ExceptionTicketCase):
    """A message that fails to send is recorded by Odoo on the mail and not raised; it is reported
    from ``_postprocess_sent_message`` with counts and fixed labels only."""

    # Tests [@ANCHOR: hams_helpdesk:exc_report_event]
    # Tests [@ANCHOR: hams_helpdesk:exc_mail_postprocess]
    # Tests [@ANCHOR: hams_helpdesk:exc_report_mail_failure]
    # Tests [@ANCHOR: hams_helpdesk:exc_mail_failure_class]

    VICTIM = "victim.person@example.org"
    SUBJECT = "Confidential subject line 8675309"
    BODY = "Dear Alice Example, your secret is hunter2"

    def make_mail(self, **extra):
        values = {
            "subject": self.SUBJECT,
            "body_html": f"<p>{self.BODY}</p>",
            "email_to": self.VICTIM,
            "email_from": "noreply@example.org",
        }
        values.update(extra)
        return self.env["mail.mail"].create(values)

    def mail_rows(self):
        return self.Fingerprint.search([("source", "=", "mail")])

    # Tests [@ANCHOR: hams_helpdesk_mail_exception_mail_mail_exception_report]
    def test_failed_send_makes_one_ticket_with_no_addresses_or_content(self):
        mail = self.make_mail()
        self.env.flush_all()
        reason = f"Connection refused talking to smtp.example.org for {self.VICTIM}: {self.BODY}"
        mail._postprocess_sent_message([], [], failure_reason=reason, failure_type="mail_smtp")
        self.env.invalidate_all()
        rows = self.mail_rows()
        self.assertEqual(len(rows), 1)
        self.assertEqual(rows.exc_type, "mail.mail.send_failure")
        self.assertIn("mail_smtp/connect", rows.frame)
        self.assertEqual(rows.ticket_id.ticket_type, "server_exception")
        stored = " ".join(
            str(value)
            for value in (
                rows.name, rows.frame, rows.route, rows.samples_json, rows.ticket_id.name,
                rows.ticket_id.description,
            )
        )
        for needle in (self.VICTIM, "example.org", "Alice", "hunter2", "Confidential", "8675309", "smtp.example"):
            self.assertNotIn(needle, stored)
        self.assertIn("messages in this batch: 1", stored)

    def test_same_failure_class_is_de_duplicated_and_other_class_is_not(self):
        mail = self.make_mail()
        self.env.flush_all()
        mail._postprocess_sent_message([], [], failure_reason="Connection refused", failure_type="mail_smtp")
        mail._postprocess_sent_message([], [], failure_reason="connection reset", failure_type="mail_smtp")
        mail._postprocess_sent_message([], [], failure_reason="535 Authentication failed", failure_type="mail_smtp")
        self.env.invalidate_all()
        rows = self.mail_rows()
        self.assertEqual(len(rows), 2)
        self.assertEqual(len(rows.mapped("ticket_id")), 2)
        # The second connect failure was refused by the gate and is counted for the next write.
        pending = [entry[1] for entry in reporter._GATE.values()]
        self.assertEqual(sorted(pending), [0, 1])

    def test_bad_recipient_failures_are_not_tickets(self):
        mail = self.make_mail(email_to="not an address")
        self.env.flush_all()
        for failure_type in sorted(scrub.MAIL_FAILURES_NOT_REPORTED):
            mail._postprocess_sent_message([], [], failure_reason="x", failure_type=failure_type)
        self.env.invalidate_all()
        self.assertFalse(self.mail_rows())

    def test_successful_postprocess_reports_nothing(self):
        mail = self.make_mail()
        self.env.flush_all()
        mail._postprocess_sent_message([], [])
        self.env.invalidate_all()
        self.assertFalse(self.mail_rows())

    def test_real_send_failure_is_reported_through_mail_mail_send(self):
        """The production path: IrMailServer.send_email raises, mail.mail._send records the failure
        on the mail and swallows it, and the hook still reports."""
        mail = self.make_mail()
        self.env.flush_all()
        # Odoo skips sending while a test runs unless this is patched, as its own mail tests do.
        self.safe_patch_object(type(self.env["ir.mail_server"]), "_disable_send", return_value=False)
        self.safe_patch_object(
            type(self.env["ir.mail_server"]), "send_email", side_effect=OSError("Connection timed out")
        )
        mail._send(raise_exception=False)
        self.env.invalidate_all()
        self.assertEqual(mail.state, "exception")
        rows = self.mail_rows()
        self.assertEqual(len(rows), 1)
        self.assertIn("timeout", rows.frame)

    def test_failure_class_vocabulary(self):
        cases = {
            "535 5.7.8 Authentication failed": "auth",
            "SSL: CERTIFICATE_VERIFY_FAILED": "tls",
            "timed out": "timeout",
            "Connection refused": "connect",
            "421 try later": "temporary_4xx",
            "550 mailbox unavailable": "permanent_5xx",
            "something odd": "other",
            False: "other",
        }
        for text, label in cases.items():
            self.assertEqual(scrub.mail_failure_class(text), label, text)

    # Tests [@ANCHOR: hams_helpdesk:exc_mail_bounce]
    # Tests [@ANCHOR: hams_helpdesk_mail_exception_mail_thread_bounce_report]
    def test_bounce_processing_failure_is_reported_and_reraised(self):
        self.env.flush_all()
        # A bounce dict without the keys Odoo reads makes the real handler raise.
        # The plain unittest assertRaises, not self.assertRaises: Odoo's wraps the block in a savepoint,
        # and its rollback would also undo the report, which is written on a cursor that joins this
        # test's transaction. It also asserts that the failure still propagates.
        with unittest.TestCase.assertRaises(self, KeyError):
            self.env["mail.thread"]._routing_handle_bounce(None, {self.VICTIM: 1})
        self.env.invalidate_all()
        rows = self.mail_rows()
        self.assertEqual(len(rows), 1)
        self.assertEqual(rows.exc_type, "builtins.KeyError")
        self.assertNotIn(self.VICTIM, rows.samples_json + rows.ticket_id.description)


def load_daemon_reporter():
    """The daemon-side helper, loaded from its file the way a daemon imports it."""
    path = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "daemon", "exception_reporter.py")
    spec = importlib.util.spec_from_file_location("hams_exception_reporter_under_test", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


@tagged("post_install", "-at_install", "standard")
class TestDaemonFailureReports(ExceptionTicketCase):
    """``report_daemon_failure``: the Odoo end of the daemon / OnFailure reporter."""

    # Tests [@ANCHOR: hams_helpdesk:exc_report_daemon_failure]
    # Tests [@ANCHOR: hams_helpdesk:exc_daemon_unit_name]
    # Tests [@ANCHOR: hams_helpdesk:exc_daemon_tail]

    def as_reporter(self):
        uid = self.env["zero_sudo.security.utils"]._get_service_uid("hams_helpdesk.user_exception_reporter_service")
        return self.Fingerprint.with_user(uid)

    def daemon_rows(self):
        return self.Fingerprint.search([("source", "=", "daemon")])

    def test_unit_failure_makes_one_scrubbed_ticket(self):
        self.env.flush_all()
        tail = "\n".join(
            (
                "starting consumer",
                "Traceback (most recent call last):",
                SECRET_MESSAGE,
                "ValueError: bad value for k6bp@example.com",
            )
        )
        answer = self.as_reporter().report_daemon_failure(
            "ses-inbound-mail-ingest.service", "unit_failed", "exit-code", tail
        )
        self.env.invalidate_all()
        self.assertEqual(answer, {"recorded": True})
        rows = self.daemon_rows()
        self.assertEqual(len(rows), 1)
        self.assertEqual(rows.module, "ses-inbound-mail-ingest.service")
        self.assertEqual(rows.route, "systemd:ses-inbound-mail-ingest.service")
        self.assertEqual(rows.ticket_id.ticket_type, "server_exception")
        stored = " ".join((rows.samples_json, rows.ticket_id.description, rows.ticket_id.name))
        for needle in ("k6bp@example.com", "203.0.113.9", "hunter2", "abcdef0123456789", "K6BP", "15551234567"):
            self.assertNotIn(needle, stored)
        self.assertIn("ValueError: <message withheld>", stored)

    def test_repeats_are_one_ticket(self):
        self.env.flush_all()
        service = self.as_reporter()
        service.report_daemon_failure("adif-processor.service", "unit_failed", "exit-code", "x")
        again = service.report_daemon_failure("adif-processor.service", "unit_failed", "exit-code", "x")
        self.env.invalidate_all()
        self.assertEqual(again, {"recorded": False})
        self.assertEqual(len(self.daemon_rows()), 1)

    def test_quota_exhausted_is_one_ticket_for_every_unit_apart_from_failures(self):
        # One ticket when the account is out of quota, from any unit that finds it out.
        self.env.flush_all()
        service = self.as_reporter()
        first = service.report_daemon_failure(
            "credential.touch.timer.service", "quota_exhausted", "exit-code", "hams_ai_agent: You've hit your weekly limit")
        again = service.report_daemon_failure(
            "ticket.triage.service", "quota_exhausted", "exit-code", "You've hit your weekly limit")
        third = service.report_daemon_failure(
            "event.ai.enrichment.service", "quota_exhausted", "exit-code", "You've hit your weekly limit")
        failure = service.report_daemon_failure("ticket.triage.service", "unit_failed", "exit-code", "x")
        self.env.invalidate_all()
        self.assertEqual(
            (first, again, third, failure), ({"recorded": True}, {"recorded": False}, {"recorded": False}, {"recorded": True}))
        rows = self.daemon_rows()
        self.assertEqual(sorted(rows.mapped("exc_type")), ["daemon.quota_exhausted", "daemon.unit_failed"])
        quota = rows.filtered(lambda row: row.exc_type == "daemon.quota_exhausted")
        self.assertEqual(quota.ticket_id.name, "Server exception: AI service quota used up")
        self.assertIn("credential.touch.timer.service", quota.samples_json)
        self.assertNotEqual(quota.ticket_id, (rows - quota).ticket_id)

    def test_quota_key_parts_do_not_depend_on_the_unit(self):
        # Tests [@ANCHOR: hams_helpdesk:exc_quota_key_parts]
        self.assertEqual(daemon_exception.quota_key_parts(), ("daemon.quota_exhausted", "claude-plan", "quota", "service:claude-plan"))
        self.assertNotEqual(daemon_exception.quota_key_parts(), daemon_exception.unit_key_parts("ticket.triage.service"))

    def test_another_account_is_refused(self):
        with self.assertRaises(AccessError):
            self.Fingerprint.report_daemon_failure("adif-processor.service", "unit_failed", "exit-code", "x")
        self.assertFalse(self.daemon_rows())

    def test_bad_input_is_refused(self):
        service = self.as_reporter()
        for unit in ("", "../etc/passwd", "a b.service", "x" * 200, "k6bp@example.com"):
            with self.assertRaises(UserError, msg=unit):
                service.report_daemon_failure(unit, "unit_failed", "exit-code", "x")
        with self.assertRaises(UserError):
            service.report_daemon_failure("a.service", "something_else", "exit-code", "x")

    def test_instance_is_dropped_from_a_template_unit(self):
        self.assertEqual(scrub.daemon_unit_name("worker@k6bp.service"), "worker@.service")
        self.assertEqual(scrub.daemon_unit_name("plain.service"), "plain.service")
        self.assertIsNone(scrub.daemon_unit_name("-bad.service"))

    def test_unit_name_pattern_refuses_a_trailing_newline(self):
        # `$` also matches before a final newline, and a unit name goes into a ticket; the pattern ends with \Z.
        # (daemon_unit_name strips first, so the pattern itself is checked.)
        self.assertIsNone(scrub._DAEMON_UNIT_RE.match("plain.service\n"))
        self.assertTrue(scrub._DAEMON_UNIT_RE.match("plain.service"))
        self.assertIsNone(scrub.daemon_unit_name("-bad.service\n"))

    def test_tail_is_bounded_and_unknown_result_is_not_stored(self):
        huge = "\n".join(f"line {number} " + "y" * 500 for number in range(500))
        cut = scrub.scrub_daemon_tail(huge)
        self.assertLessEqual(len(cut.split("\n")), scrub.DAEMON_TAIL_LINES)
        self.assertLessEqual(len(cut), scrub.DAEMON_TAIL_LIMIT)
        self.env.flush_all()
        self.as_reporter().report_daemon_failure("a.service", "consumer_exception", "k6bp@example.com", huge)
        self.env.invalidate_all()
        rows = self.daemon_rows()
        self.assertIn("result:unknown", rows.frame)
        self.assertNotIn("example.com", rows.samples_json)


@tagged("post_install", "-at_install", "standard")
class TestDaemonReporterHelper(RealTransactionCase):
    """The daemon-side helper against the real JSON-2 endpoint with a real API key of the reporter
    service account: the path the OnFailure unit and a daemon's ``reporting_failures`` take."""

    # Tests [@ANCHOR: hams_helpdesk:daemon_post_report]
    # Tests [@ANCHOR: hams_helpdesk:daemon_load_key]
    # Tests [@ANCHOR: hams_helpdesk:daemon_report_unit]
    # Tests [@ANCHOR: hams_helpdesk:daemon_report_exception]
    # Tests [@ANCHOR: hams_helpdesk:daemon_reporting_failures]
    # Tests [@ANCHOR: hams_helpdesk:daemon_frames_only]
    # Tests [@ANCHOR: hams_helpdesk:daemon_journal_tail]
    # Tests [@ANCHOR: hams_helpdesk:daemon_unit_result]

    def setUp(self):
        super().setUp()
        reporter._GATE.clear()
        reporter._RECENT_WRITES.clear()
        self.addCleanup(reporter._GATE.clear)
        self.addCleanup(reporter._RECENT_WRITES.clear)
        self.helper = load_daemon_reporter()
        self.helper._LAST_REPORT.clear()
        # The reports these tests post commit on the server's own connection; leave none for the next test.
        # Rows an earlier test class committed go first, and the baseline is counted after that drop,
        # or the first test here would report them as a leak of -1.
        self.drop_committed_reports()
        self.addCleanup(self.drop_committed_reports)
        self._initial_counts = count_rows_in_batches(self.registry.db_name, self._tables)
        uid = self.env["zero_sudo.security.utils"]._get_service_uid("hams_helpdesk.user_exception_reporter_service")
        # The key comes from the Daemon Key Manager, as in production: the registry row its post_init_hook made for this account.
        manager_uid = self.env["zero_sudo.security.utils"]._get_service_uid("daemon_key_manager.user_daemon_key_manager_service")
        registry = self.env["daemon.key.registry"].with_user(manager_uid).search([("user_id", "=", uid)], limit=1)
        self.assertTrue(registry, "the reporter service account must have a Daemon Key Manager registry row")
        key = registry._mint_key("daemon failure test")
        self.env.cr.commit()
        handle = tempfile.NamedTemporaryFile("w", suffix=".env", delete=False)
        self.addCleanup(os.unlink, handle.name)
        with handle:
            handle.write(f"ODOO_RPC_LOGIN=exception_reporter_service_internal\nODOO_RPC_KEY={key}\n")
        os.chmod(handle.name, 0o600)
        self.key_file = handle.name
        self.options = {"url": self.base_url(), "key_file": self.key_file, "database": self.env.cr.dbname}

    def drop_committed_reports(self):
        self.env.cr.rollback()
        drop_leaked_reports(self.env)
        self.env.cr.commit()

    def rows(self):
        self.env.cr.rollback()
        self.env.invalidate_all()
        return self.env["hams_helpdesk.exception.fingerprint"].search([("source", "=", "daemon")])

    def test_report_unit_reaches_a_ticket(self):
        answer = self.helper.post_report(
            {"unit": "dx-firehose.service", "kind": "unit_failed", "result": "signal", "journal_tail": "boom"},
            **self.options,
        )
        self.assertEqual(answer, {"recorded": True})
        rows = self.rows()
        self.assertEqual(rows.module, "dx-firehose.service")
        self.assertEqual(rows.ticket_id.ticket_type, "server_exception")

    def test_reporting_failures_reports_then_raises_the_same_exception(self):
        secret = "bad value for k6bp@example.com"
        with self.assertRaises(KeyError) as caught:
            with self.helper.reporting_failures("club-crawl.service", **self.options):
                raise KeyError(secret)
        self.assertEqual(caught.exception.args, (secret,))
        rows = self.rows()
        self.assertEqual(len(rows), 1)
        self.assertEqual(rows.exc_type, "daemon.consumer_exception")
        self.assertNotIn("example.com", rows.samples_json)
        self.assertIn("KeyError", rows.samples_json)

    def test_reporting_failures_does_not_report_a_stop_signal(self):
        with self.assertRaises(SystemExit):
            with self.helper.reporting_failures("club-crawl.service", **self.options):
                raise SystemExit(0)
        self.assertFalse(self.rows())

    def test_a_failed_report_never_hides_the_original_exception(self):
        broken = dict(self.options, key_file="/nonexistent/key.env")
        with self.assertRaises(ZeroDivisionError):
            with self.helper.reporting_failures("club-crawl.service", **broken):
                raise ZeroDivisionError("raises on purpose")
        self.assertFalse(self.rows())

    def test_a_wrong_key_is_refused_without_leaking_it(self):
        with open(self.key_file, "w", encoding="utf-8") as handle:
            handle.write("ODOO_RPC_KEY=not-a-real-key\n")
        with self.assertRaises(self.helper.ReportError) as caught:
            self.helper.post_report({"unit": "a.service", "kind": "unit_failed"}, **self.options)
        self.assertNotIn("not-a-real-key", str(caught.exception))
        self.assertNotIn(self.options["url"], str(caught.exception))

    def test_missing_key_file_fails_fast(self):
        with self.assertRaises(self.helper.ReportError):
            self.helper.load_key("/nonexistent/key.env")

    def test_reports_are_limited_to_one_a_minute_per_name(self):
        exc = TypeError("x")
        self.assertIsNotNone(self.helper.report_exception("limit.service", exc, **self.options))
        self.assertIsNone(self.helper.report_exception("limit.service", exc, **self.options))

    def test_the_key_file_is_the_reporters_own_never_the_daemons_odoo_key_file(self):
        # A daemon's unit sets ODOO_KEY_FILE to the daemon's own key, which the endpoint refuses.
        seen = []

        def fake_load_key(path):
            seen.append(path)
            raise self.helper.ReportError("stop here")

        saved = {name: os.environ.get(name) for name in ("ODOO_KEY_FILE", "EXCEPTION_REPORTER_KEY_FILE")}

        def restore():
            for name, value in saved.items():
                if value is None:
                    os.environ.pop(name, None)
                else:
                    os.environ[name] = value

        self.addCleanup(restore)
        self.safe_patch_object(self.helper, "load_key", new=fake_load_key)
        os.environ["ODOO_KEY_FILE"] = "/opt/hams/etc/keys/some_daemon.env"
        os.environ.pop("EXCEPTION_REPORTER_KEY_FILE", None)
        with self.assertRaises(self.helper.ReportError):
            self.helper.post_report({"unit": "a.service", "kind": "unit_failed"}, url="http://odoo.invalid:1")
        os.environ["EXCEPTION_REPORTER_KEY_FILE"] = "/run/other/key.env"
        with self.assertRaises(self.helper.ReportError):
            self.helper.post_report({"unit": "a.service", "kind": "unit_failed"}, url="http://odoo.invalid:1")
        self.assertEqual(seen, ["/opt/hams/etc/keys/exception_report/exception_reporter.env", "/run/other/key.env"])

    def test_main_rejects_other_arguments(self):
        self.assertEqual(self.helper.main(["nonsense"]), 2)

    def test_frames_only_carries_no_message(self):
        try:
            raise_type_error("secret k6bp@example.com")
        except TypeError as exc:
            text = self.helper.frames_only(exc)
        self.assertNotIn("example.com", text)
        self.assertIn("TypeError", text)
        self.assertIn("raise_type_error", text)

    def test_journal_and_result_readers_return_text_for_a_real_unit(self):
        # Read-only calls against this machine's own systemd: a real unit name is not needed, the
        # readers must give a string either way and never raise.
        self.assertIsInstance(self.helper.journal_tail("no-such-unit-for-test.service"), str)
        self.assertIsInstance(self.helper.unit_result("no-such-unit-for-test.service"), str)


@tagged("post_install", "-at_install", "standard")
class TestExceptionHooks(RealTransactionCase):
    """Real connections and real commits: the hooks run the way they do in production, in the
    request's own transaction, and the report has to survive that transaction's rollback."""

    # Tests [@ANCHOR: hams_helpdesk:exc_report_request_exception]
    # Tests [@ANCHOR: hams_helpdesk:exc_ir_http_handle_error]
    # Tests [@ANCHOR: hams_helpdesk:exc_ir_http_pre_dispatch]
    # Tests [@ANCHOR: hams_helpdesk:exc_ir_cron_callback]
    # Tests [@ANCHOR: hams_helpdesk:exc_write_report]

    def setUp(self):
        super().setUp()
        reporter._GATE.clear()
        reporter._RECENT_WRITES.clear()
        self.addCleanup(reporter._GATE.clear)
        self.addCleanup(reporter._RECENT_WRITES.clear)
        self.Fingerprint = self.env["hams_helpdesk.exception.fingerprint"]
        # Real commits: nothing rolls these rows back, so every test starts and ends with none.
        self.drop_committed_reports()
        self.addCleanup(self.drop_committed_reports)
        # RealTransactionCase counted rows before the drop above; a row an earlier test or the harness
        # committed would otherwise show up at teardown as a leak of -1. Count again from the clean start.
        self._initial_counts = count_rows_in_batches(self.registry.db_name, self._tables)

    def drop_committed_reports(self):
        self.env.cr.rollback()
        drop_leaked_reports(self.env)
        self.env.cr.commit()

    def rows(self, domain=()):
        self.env.cr.rollback()  # a fresh snapshot: the reporter committed on its own connection
        self.env.invalidate_all()
        return self.Fingerprint.search(list(domain))

    def test_rpc_error_from_the_web_client_makes_exactly_one_ticket(self):
        self.authenticate("admin", "admin")
        route = "/web/dataset/call_kw/res.partner.no_such_method"
        params = {"model": "res.partner", "method": "no_such_method", "args": [[]], "kwargs": {}}
        for _ in range(3):
            response = self.opener.post(
                self.base_url() + route,
                json={"id": 0, "jsonrpc": "2.0", "method": "call", "params": params},
            )
            self.assertIn("error", response.json())
        rows = self.rows()
        self.assertEqual(len(rows), 1)
        self.assertEqual(rows.exc_type, "builtins.AttributeError")
        self.assertEqual(rows.source, "rpc")
        self.assertEqual(rows.route, route)
        self.assertEqual(rows.occurrence_count, 1)
        self.assertEqual(rows.ticket_id.ticket_type, "server_exception")
        self.assertEqual(rows.last_user_id, self.env.ref("base.user_admin").id)

    def test_visit_to_a_login_only_page_without_a_valid_session_makes_no_ticket(self):
        # Odoo answers this with a redirect to the login page; hams.com saw it from every scanner
        # and expired tab. A browser-like agent, so the bot-agent rule is not what filters it.
        self.opener.headers["User-Agent"] = "Mozilla/5.0 (X11; Linux x86_64) Firefox/130.0"
        for cookie in (None, "deadbeef" * 5):
            reporter._GATE.clear()
            self.opener.cookies.clear()
            if cookie:
                self.opener.cookies.set("session_id", cookie)
            response = self.url_open("/my/privacy", allow_redirects=False)
            self.assertEqual(response.status_code, 303)
        self.assertFalse(self.rows())

    def test_a_report_from_a_request_with_no_valid_user_still_reaches_the_on_duty_admin(self):
        # A production failure to guard against: the assignment email is rendered while the failed request
        # is still the ambient one, and QWeb helpers that read request.env.user got an empty user and
        # raised "Expected singleton: res.users()", so the ticket was lost. Every exception class is
        # forced through (SessionExpiredException is filtered now) with a session that has no user.
        staff = self.env["res.users"].create(
            {
                "name": "Exception Duty",
                "login": "exception_duty",
                "email": "duty@example.com",
                "group_ids": [(6, 0, [self.env.ref("hams_helpdesk.group_helpdesk_user").id])],
            }
        )
        self.env.cr.commit()
        self.safe_patch_object(
            type(self.env["calendar.event"]), "get_current_on_duty_admin", lambda self: staff, create=True
        )
        self.safe_patch_object(scrub, "is_expected", new=lambda *args, **kwargs: False)
        self.opener.headers["User-Agent"] = "Mozilla/5.0 (X11; Linux x86_64) Firefox/130.0"
        self.opener.cookies.set("session_id", "deadbeef" * 5)
        with self.assertNoLogs("hams_helpdesk.exception_reporter", level="ERROR"):
            self.url_open("/my/privacy", allow_redirects=False)
        rows = self.rows()
        self.assertEqual(len(rows), 1)
        self.assertEqual(rows.ticket_id.user_id, staff)

    def test_not_found_page_makes_no_ticket(self):
        self.url_open("/this/page/does/not/exist-12345")
        self.assertFalse(self.rows())

    # Tests [@ANCHOR: hams_helpdesk_ir_cron_exception_ir_cron_exception_report]
    def test_failing_cron_job_is_reported_and_still_raises(self):
        cron = self.env["ir.cron"].create(
            {
                "name": "Exception ticket test job",
                "model_id": self.env.ref("base.model_res_partner").id,
                "state": "code",
                "code": "raise_cron_failure = {}['missing']",
                "interval_number": 1,
                "interval_type": "days",
                "active": False,
            }
        )
        self.env.cr.commit()
        # Not assertRaises: Odoo's wraps the block in a savepoint, which the job's own rollback
        # (real here, as in production) destroys.
        raised = False
        try:
            cron._callback(cron.cron_name, cron.ir_actions_server_id.id)
        except ValueError as error:
            raised = True
            _logger.debug("the job failed as expected: %r", error)
        self.assertTrue(raised, "the cron failure must still propagate")
        rows = self.rows([("source", "=", "cron")])
        self.assertEqual(len(rows), 1)
        self.assertEqual(rows.route, "cron: Exception ticket test job")
        # safe_eval wraps every server-action error in a ValueError; the ticket names the real one.
        self.assertEqual(rows.exc_type, "builtins.KeyError")

    # Tests [@ANCHOR: hams_helpdesk:exc_cron_logged_failures]
    # Tests [@ANCHOR: hams_helpdesk:exc_cron_logged_failures_init]
    # Tests [@ANCHOR: hams_helpdesk:exc_cron_logged_failures_emit]
    def test_cron_job_that_logs_a_handled_failure_and_finishes_still_makes_a_ticket(self):
        def handled_and_logged(_model):
            try:
                int("not a number")
            except ValueError:
                _logger.exception("record 7 could not be processed; tried again next run")

        cron = self.env["ir.cron"].create(
            {
                "name": "Exception ticket logged job",
                "model_id": self.env.ref("base.model_res_partner").id,
                "state": "code",
                "code": "model.hunt_logged_failure()",
                "interval_number": 1,
                "interval_type": "days",
                "active": False,
            }
        )
        self.env.cr.commit()
        self.safe_patch_object(type(self.env["res.partner"]), "hunt_logged_failure", new=handled_and_logged, create=True)
        cron._callback(cron.cron_name, cron.ir_actions_server_id.id)
        rows = self.rows([("source", "=", "cron")])
        self.assertEqual(len(rows), 1, "a failure the job caught and only logged must reach a ticket")
        self.assertEqual(rows.route, "cron: Exception ticket logged job")
        self.assertEqual(rows.exc_type, "builtins.ValueError")

    def test_report_survives_the_rollback_of_the_failed_transaction(self):
        exc = TypeError("bad")
        with self.assertRaises(psycopg2.errors.DivisionByZero):
            with mute_logger("odoo.sql_db"):
                self.env.cr.execute("SELECT 1/0")  # audit-ignore-sql: aborts the transaction on purpose
        # The transaction is now aborted, as a failed request's would be.
        written = reporter.report_exception(
            self.env.registry, exc, "rpc", uid=2, logged_in=True, path="/web/dataset/call_kw/a.b"
        )
        self.assertTrue(written)
        self.assertEqual(len(self.rows()), 1)

    def test_a_row_another_test_or_the_harness_committed_is_gone_before_a_test_starts(self):
        self.assertTrue(reporter.report_exception(self.env.registry, KeyError("stray"), "rpc", uid=2, logged_in=True, path="/stray"))
        self.assertTrue(self.rows())
        self.drop_committed_reports()
        self.assertFalse(self.rows())


@tagged("post_install", "-at_install", "standard")
class TestDropLeakedReports(ExceptionTicketCase):
    def test_rows_and_tickets_present_before_a_test_are_gone_for_it(self):
        self.assertTrue(self.report(self.caught(raise_attribute_error), "rpc"))
        self.assertTrue(self.fingerprints())
        self.assertTrue(self.Ticket.search([]))
        drop_leaked_reports(self.env)
        self.assertFalse(self.fingerprints())
        self.assertFalse(self.Ticket.search([]))
