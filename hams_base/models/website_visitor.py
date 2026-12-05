# -*- coding: utf-8 -*-
# Copyright © Bruce Perens K6BP. License: AGPL-3.0.
import logging

from psycopg2 import errors

from odoo import api, models
from odoo.http import request
from odoo.tools import SQL, mute_logger

_logger = logging.getLogger(__name__)

# The errors odoo.service.model retries the whole request on (PG_CONCURRENCY_EXCEPTIONS_TO_RETRY).
_CONCURRENCY_ERRORS = (errors.SerializationFailure, errors.DeadlockDetected, errors.LockNotAvailable)


# [@ANCHOR: hams_base_website_visitor_website_visitor]
class WebsiteVisitor(models.Model):
    _inherit = "website.visitor"

    # Same window as core's own `_add_tracking` ("a track at most every 30 minutes").
    TRACK_DEDUP_MINUTES = 30

    # [@ANCHOR: hams_base:visitor_track_dedup]
    # [@ANCHOR: hams_base:visitor_upsert_conflict_skips_tracking]
    @api.model
    def _handle_webpage_dispatch(self, website_page):
        """Do not UPSERT the visitor and INSERT a website.track row again for a page this visitor already viewed.

        Core runs `_upsert_visitor` plus a `website_track` INSERT on every 200 response of a tracked page (/event,
        /blog ...). The visitor is one row per session, so requests that share a session (a crawler, an embedded
        client, a browser with many tabs, the 40 virtual users of the hams1 readiness audit load test) all write the
        same row at once. PostgreSQL answers with a serialization failure, Odoo retries the whole request (110
        queries became 207, 304, 401, 499: one more full copy of the request per retry) and after five tries the
        request is a 500. The same path also adds one `website_track` row per page view without bound.

        A read does not conflict, so check first whether this session already has a track for this exact URL
        within `TRACK_DEDUP_MINUTES` and, if so, write nothing.

        The dedup does not help a client that keeps the session cookie and fetches different tracked URLs in parallel
        (single-IP scrapers with a browser user agent on /event, tickets 170 and 201): their upserts still hit the one
        visitor row at once. Tracking is best effort, so a concurrency error in the upsert rolls back to a savepoint
        and drops only this page view's track instead of retrying and failing the page."""
        if self._track_exists_for_this_request():
            return None
        try:
            with self.env.cr.savepoint():
                # odoo.sql_db logs every failed statement at ERROR (with the SQL and the visitor's token) before this handler
                # sees the exception; the INFO line below is the record of the handled case.
                with mute_logger("odoo.sql_db"):
                    return super()._handle_webpage_dispatch(website_page)
        except _CONCURRENCY_ERRORS as error:
            _logger.info("Visitor track skipped on a concurrent upsert of the same visitor: %s", type(error).__name__)
            return None

    # [@ANCHOR: hams_base:visitor_track_exists]
    @api.model
    def _track_exists_for_this_request(self):
        try:
            token = self._get_access_token()
        except ValueError:
            return False
        self.env.cr.execute(SQL(
            """
            SELECT 1
              FROM website_track t
              JOIN website_visitor v ON v.id = t.visitor_id
             WHERE v.access_token = %(token)s
               AND t.url = %(url)s
               AND t.visit_datetime > (now() at time zone 'UTC') - make_interval(mins => %(minutes)s)
             LIMIT 1
            """,
            token=str(token), url=request.httprequest.url, minutes=self.TRACK_DEDUP_MINUTES,
        ))
        return bool(self.env.cr.fetchone())
