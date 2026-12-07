# -*- coding: utf-8 -*-
import logging
from types import SimpleNamespace
from unittest.mock import MagicMock

from psycopg2 import errors

from odoo.addons.hams_base.models import website_visitor as visitor_module
from odoo.addons.website.models import website_visitor as core_visitor_module
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase
from odoo.tests import tagged

TOKEN = "0123456789abcdef0123456789abcdef"
URL = "http://hams.test/event"


@tagged("post_install", "-at_install")
class TestVisitorTrackDedup(HamsTransactionCase):
    """Tests [@ANCHOR: hams_base:visitor_track_dedup] (hams1 readiness audit row 13).

    The decision is tested directly against real visitor and track rows; only the HTTP request object and the
    core method that would do the writes are replaced."""

    def setUp(self):
        super().setUp()
        self.visitors = self.env["website.visitor"]
        self.visitor = self.visitors.create({"access_token": TOKEN})
        self.core_write = MagicMock(name="core _get_visitor_from_request")
        self.safe_patch_object(type(self.visitors), "_get_visitor_from_request", self.core_write)
        self.safe_patch_object(type(self.visitors), "_get_access_token", lambda model: TOKEN)
        self._request(URL)

    def _request(self, url):
        fake = SimpleNamespace(httprequest=SimpleNamespace(url=url))
        self.safe_patch_object(visitor_module, "request", fake)
        self.safe_patch_object(core_visitor_module, "request", fake)

    def _track(self, url=URL, minutes_ago=0):
        track = self.env["website.track"].create({"visitor_id": self.visitor.id, "url": url})
        if minutes_ago:
            self.env.cr.execute(
                "UPDATE website_track SET visit_datetime = visit_datetime - make_interval(mins => %s) WHERE id = %s",
                [minutes_ago, track.id],
            )
        return track

    # Tests [@ANCHOR: hams_base_website_visitor_website_visitor]
    def test_a_recent_track_for_the_same_url_skips_every_write(self):
        # Tests [@ANCHOR: hams_base:visitor_track_exists]
        self._track()
        self.assertTrue(self.visitors._track_exists_for_this_request())
        self.visitors._handle_webpage_dispatch(False)
        self.core_write.assert_not_called()

    def test_no_track_means_core_runs_and_writes(self):
        self.assertFalse(self.visitors._track_exists_for_this_request())
        self.visitors._handle_webpage_dispatch(False)
        self.core_write.assert_called_once()

    def test_a_different_url_is_still_tracked(self):
        self._track(url="http://hams.test/blog")
        self.assertFalse(self.visitors._track_exists_for_this_request())
        self.visitors._handle_webpage_dispatch(False)
        self.core_write.assert_called_once()

    def test_an_old_track_no_longer_suppresses(self):
        self._track(minutes_ago=self.visitors.TRACK_DEDUP_MINUTES + 15)
        self.assertFalse(self.visitors._track_exists_for_this_request())

    def test_a_track_just_inside_the_window_still_suppresses(self):
        self._track(minutes_ago=self.visitors.TRACK_DEDUP_MINUTES - 5)
        self.assertTrue(self.visitors._track_exists_for_this_request())

    def test_another_sessions_track_does_not_suppress(self):
        other = self.visitors.create({"access_token": "f" * 32})
        self.env["website.track"].create({"visitor_id": other.id, "url": URL})
        self.assertFalse(self.visitors._track_exists_for_this_request())

    def test_no_request_context_means_no_suppression(self):
        self.safe_patch_object(type(self.visitors), "_get_access_token", MagicMock(side_effect=ValueError("no request")))
        self.assertFalse(self.visitors._track_exists_for_this_request())


@tagged("post_install", "-at_install")
class TestVisitorUpsertConflict(HamsTransactionCase):
    """Tests [@ANCHOR: hams_base:visitor_upsert_conflict_skips_tracking] (tickets 170 and 201).

    A scraper that keeps Odoo's session cookie and fetches /event pages in parallel shares one visitor row
    across all its requests, so their upserts conflict under REPEATABLE READ. The conflict must cost only the
    track, not the page: the failed upsert is rolled back to a savepoint and the request goes on."""

    def setUp(self):
        super().setUp()
        self.visitors = self.env["website.visitor"]
        self.safe_patch_object(type(self.visitors), "_get_access_token", lambda model: TOKEN)
        fake = SimpleNamespace(httprequest=SimpleNamespace(url=URL))
        self.safe_patch_object(visitor_module, "request", fake)
        self.safe_patch_object(core_visitor_module, "request", fake)

    def _core_write_then_raise(self, error):
        def core(model, force_create=False, force_track_values=None):
            # A real write inside the upsert's scope, then the concurrency error PostgreSQL raises.
            model.env.cr.execute("INSERT INTO website_visitor (access_token, visit_count) VALUES (%s, 1)", ["e" * 32])
            raise error
        self.safe_patch_object(type(self.visitors), "_get_visitor_from_request", core)

    def test_a_serialization_failure_skips_the_track_and_keeps_the_request(self):
        self._core_write_then_raise(errors.SerializationFailure("could not serialize access due to concurrent update"))
        self.assertIsNone(self.visitors._handle_webpage_dispatch(False))
        # The transaction is still usable and the half-done upsert was rolled back.
        self.env.cr.execute("SELECT count(*) FROM website_visitor WHERE access_token = %s", ["e" * 32])
        self.assertEqual(self.env.cr.fetchone()[0], 0)

    def test_a_handled_serialization_failure_logs_no_sql_db_error(self):
        def core(model, force_create=False, force_track_values=None):
            # What odoo.sql_db does for a failed statement, then the error itself.
            logging.getLogger("odoo.sql_db").error("bad query: INSERT INTO website_visitor ...")
            raise errors.SerializationFailure("could not serialize access due to concurrent update")
        self.safe_patch_object(type(self.visitors), "_get_visitor_from_request", core)
        with self.assertNoLogs("odoo.sql_db", level="ERROR"):
            self.assertIsNone(self.visitors._handle_webpage_dispatch(False))

    def test_other_database_errors_still_raise(self):
        self._core_write_then_raise(errors.UniqueViolation("duplicate key"))
        with self.assertRaises(errors.UniqueViolation):
            self.visitors._handle_webpage_dispatch(False)
