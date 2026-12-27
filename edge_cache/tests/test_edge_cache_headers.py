# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-

from odoo.tests.common import tagged
from odoo.addons.zero_sudo.tests.common import HamsHttpCase
from odoo.addons.edge_cache.models import ir_http as cloudflare_ir_http
from odoo.addons.edge_cache.models.ir_http import (
    EDGE_CACHEABLE_MARKER,
    IrHttp as CloudflareIrHttp,
)
from odoo.http import Response


@tagged("post_install", "-at_install")
class TestEdgeCacheHeaders(HamsHttpCase):
    def setUp(self):
        super().setUp()
        # Create a user to test authenticated routes
        self.user = self.env["res.users"].create(
            {
                "name": "CF Tester",
                "login": "cf_tester",
                "password": "password123",
                "group_ids": [(6, 0, [self.env.ref("base.group_portal").id])],
            }
        )

    # Tests [@ANCHOR: edge_cache_ir_http_ir_http]
    def test_01_static_asset_caching(self):
        # [@ANCHOR: test_cf_static_asset_caching]

        # Tests [@ANCHOR: COMM_ir_http_post_dispatch_headers]
        """Verify media and assets receive the correct cache headers."""

        # 1. Test Private Attachment (MUST NOT CACHE)
        # Using a route that is explicitly in the nocache list
        # We test both /odoo and /web prefixes
        response_odoo = self.url_open(
            "/web/login", allow_redirects=False
        )  # fmt: skip
        self.assertEqual(
            response_odoo.headers.get("Cloudflare-CDN-Cache-Control"),
            "no-cache, no-store",
            "Backend routes MUST NOT be cached at the edge.",
        )

        company_id = self.env.company.id
        response_web = self.url_open(
            f"/odoo/image/res.company/{company_id}/logo"
        )  # fmt: skip
        self.assertEqual(
            response_web.headers.get("Cloudflare-CDN-Cache-Control"),
            "no-cache, no-store",
            "Technical /web/ routes MUST NOT be cached aggressively.",
        )

        # 1b. /web/static files are served by Odoo's _serve_static(), which never calls
        # ir.http._post_dispatch, so this module cannot (and no longer tries to) set
        # Cloudflare headers on them. Only /web/assets is reachable for the long-TTL branch.
        response_static = self.url_open("/web/static/img/logo.png")
        self.assertEqual(response_static.status_code, 200)
        self.assertNotIn(
            "Cloudflare-CDN-Cache-Control",
            response_static.headers,
            "_serve_static bypasses _post_dispatch; no CF header is expected here.",
        )
        self.assertIn("max-age", response_static.headers.get("Cache-Control", ""))

        # 2. Test Core Asset (MUST CACHE)
        # We isolate the method execution to completely bypass Werkzeug's LocalProxy environment
        # which crashes when testing raw middleware without an active HTTP thread.

        class DummyBase:
            @classmethod
            def _post_dispatch(cls, response):
                return response

        class DummyIrHttp(CloudflareIrHttp, DummyBase):
            pass

        mock_response = Response()
        mock_request = type("MockRequest", (object,), {})()
        mock_request.httprequest = type("MockHttpRequest", (object,), {})()
        mock_request.httprequest.path = "/web/assets/1/dummy.js"

        self.safe_patch(
            "odoo.addons.edge_cache.models.ir_http.request", new=mock_request
        )
        res = DummyIrHttp._post_dispatch(mock_response)

        self.assertEqual(
            res.headers.get("Cloudflare-CDN-Cache-Control"),
            "max-age=31536000",
            "Static assets MUST be cached at the edge for 1 year.",
        )

    def test_01b_debug_asset_bundle_never_edge_cached(self):
        """/web/assets/debug/... (debug=assets) is a fixed URL whose content changes on every edit; a
        year at the edge would serve the old bundle to every later visitor."""

        class DummyBase:
            @classmethod
            def _post_dispatch(cls, response):
                return response

        class DummyIrHttp(CloudflareIrHttp, DummyBase):
            pass

        mock_request = type("MockRequest", (object,), {})()
        mock_request.httprequest = type("MockHttpRequest", (object,), {})()
        self.safe_patch("odoo.addons.edge_cache.models.ir_http.request", new=mock_request)
        # The website module serves the same bundle under /web/assets/<website_id>/debug/.
        for path in ("/web/assets/debug/web.assets_frontend.js", "/web/assets/1/debug/web.assets_frontend.js"):
            mock_request.httprequest.path = path
            res = DummyIrHttp._post_dispatch(Response())
            self.assertEqual(res.headers.get("Cloudflare-CDN-Cache-Control"), "no-cache, no-store", path)

    def test_02_dynamic_route_no_store(self):
        # Tests [@ANCHOR: cf_nocache_routes]
        """Verify dynamic and API routes explicitly forbid edge caching."""
        self.authenticate("cf_tester", "password123")

        # Test /my/ portal route
        response = self.url_open("/my/home")
        self.assertEqual(response.status_code, 200)
        self.assertEqual(
            response.headers.get("Cloudflare-CDN-Cache-Control"),
            "no-cache, no-store",
            "Portal and authenticated routes MUST NOT be cached at the edge.",
        )

        # Test /api/ route (even if it 404s or 400s, the middleware applies the header)
        response_api = self.url_open("/api/v1/user_websites/test")
        self.assertEqual(
            response_api.headers.get("Cloudflare-CDN-Cache-Control"),
            "no-cache, no-store",
            "API routes MUST NOT be cached at the edge.",
        )

    def test_04_website_cache_tag_localproxy(self):
        # [@ANCHOR: COMM_test_04_website_cache_tag_localproxy]
        """Verify that cache tags are added correctly via getattr on request."""

        class DummyBase:
            @classmethod
            def _post_dispatch(cls, response):
                return response

        class DummyIrHttp(CloudflareIrHttp, DummyBase):
            pass

        mock_response = Response()

        class MockWebsite:
            id = 99

        class MockRequest:
            env = type(
                "MockEnv",
                (object,),
                {
                    "user": type(
                        "MockUser", (object,), {"_is_public": lambda self: True}
                    )()
                },
            )()
            website = MockWebsite()
            httprequest = type(
                "MockHttpRequest",
                (object,),
                {"path": "/some-public-route", "method": "GET", "cookies": {}, "headers": {}},
            )()

            # Simulate Werkzeug's LocalProxy hiding __dict__ properties when accessed directly via __dict__
            @property
            def __dict__(self):
                return {}

        mock_request = MockRequest()

        self.safe_patch(
            "odoo.addons.edge_cache.models.ir_http.request", new=mock_request
        )

        # Only a response the page opted in (website.page sets this marker) is cached and tagged.
        mock_response.headers[EDGE_CACHEABLE_MARKER] = "1"
        res = DummyIrHttp._post_dispatch(mock_response)
        self.assertIn("odoo-website-99", res.headers.get("Cache-Tag", ""))
        self.assertNotIn(EDGE_CACHEABLE_MARKER, res.headers, "the marker never reaches the client")

    def test_05_non_website_request_falls_back_without_a_cache_tag(self):
        # [@ANCHOR: COMM_test_05_non_website_request_no_cache_tag]
        """The other real branch of _post_dispatch's website lookup --
        never exercised before this: a request Odoo's website framework
        never routed (most JSON-RPC/API requests) has no `website`
        attribute on the real request object at all, not a None value.
        An opted-in response must still be cached (max-age=86400) without a
        Cache-Tag header, not raise; one that did not opt in is not cached
        at all (2026-10-03: public HTML is opt-in, default uncached)."""

        class DummyBase:
            @classmethod
            def _post_dispatch(cls, response):
                return response

        class DummyIrHttp(CloudflareIrHttp, DummyBase):
            pass

        mock_response = Response()

        class MockRequest:
            env = type(
                "MockEnv",
                (object,),
                {
                    "user": type(
                        "MockUser", (object,), {"_is_public": lambda self: True}
                    )()
                },
            )()
            # Deliberately no `website` attribute at all -- accessing
            # request.website below must raise AttributeError, the real
            # condition _post_dispatch's own try/except handles.
            httprequest = type(
                "MockHttpRequest",
                (object,),
                {"path": "/some-public-route", "method": "GET", "cookies": {}, "headers": {}},
            )()

            @property
            def __dict__(self):
                return {}

        mock_request = MockRequest()

        self.safe_patch(
            "odoo.addons.edge_cache.models.ir_http.request", new=mock_request
        )

        res = DummyIrHttp._post_dispatch(Response())
        self.assertEqual(
            res.headers.get("Cloudflare-CDN-Cache-Control"),
            "no-cache, no-store",
            "A response that did not opt in is never cached at the edge.",
        )

        mock_response.headers[EDGE_CACHEABLE_MARKER] = "1"
        res = DummyIrHttp._post_dispatch(mock_response)
        self.assertEqual(
            res.headers.get("Cloudflare-CDN-Cache-Control"),
            "max-age=86400",
            "An opted-in public response must get the semi-static caching default.",
        )
        self.assertNotIn(
            "Cache-Tag",
            res.headers,
            "No website means no odoo-website-<id> Cache-Tag to add.",
        )

    def test_06_error_response_is_not_pinned_at_the_edge(self):
        # Tests [@ANCHOR: COMM_ir_http_post_dispatch_headers]
        """A transient 500/404 must not get the same long-TTL edge caching as a
        genuinely successful response, on either the static-asset branch
        (max-age=31536000) or the semi-static-page branch (max-age=86400)
        -- that would pin the error at Cloudflare's edge long after origin recovers.
        Both branches must fall back to no-cache on a non-200/304 status."""

        class DummyBase:
            @classmethod
            def _post_dispatch(cls, response):
                return response

        class DummyIrHttp(CloudflareIrHttp, DummyBase):
            pass

        class MockRequest:
            env = type(
                "MockEnv",
                (object,),
                {
                    "user": type(
                        "MockUser", (object,), {"_is_public": lambda self: True}
                    )()
                },
            )()
            httprequest = type(
                "MockHttpRequest",
                (object,),
                {"path": "/some-public-route", "method": "GET", "cookies": {}, "headers": {}},
            )()

            @property
            def __dict__(self):
                return {}

        mock_request = MockRequest()
        # Scoped to the test body, not safe_patch()'s addCleanup: HamsHttpCase.tearDown() probes the
        # real server (/odoo/health) before cleanups run, and that real request must not be served
        # with this mock as the module's `request` global.
        with self.safe_patch_object_cm(cloudflare_ir_http, "request", new=mock_request):
            # Semi-static branch (3): a 500 must not get max-age=86400, even opted in.
            error_response = Response(status=500)
            error_response.headers[EDGE_CACHEABLE_MARKER] = "1"
            res = DummyIrHttp._post_dispatch(error_response)
            self.assertEqual(
                res.headers.get("Cloudflare-CDN-Cache-Control"),
                "no-cache, no-store",
                "A 500 response must not be cached at the edge as semi-static content.",
            )

            # Static-asset branch (1): a 404 for a missing asset must not get
            # max-age=31536000 either.
            mock_request.httprequest.path = "/web/assets/1/missing.js"
            missing_asset_response = Response(status=404)
            res = DummyIrHttp._post_dispatch(missing_asset_response)
            self.assertEqual(
                res.headers.get("Cloudflare-CDN-Cache-Control"),
                "no-cache, no-store",
                "A 404 static-asset response must not be cached at the edge for a year.",
            )

    def test_07_error_responses_are_no_store(self):
        # [@ANCHOR: COMM_test_error_responses_are_no_store]
        # Tests [@ANCHOR: COMM_cloudflare_error_never_stored]
        # Tests [@ANCHOR: COMM_ir_http_handle_error_no_store]
        """Every 4xx/5xx answer carries Cache-Control: no-store, on a public route and a real miss."""
        for path in (
            "/definitely-not-a-route-9c4e1b58",
            "/blog/definitely-not-a-post-9c4e1b58",
            # A stale asset bundle link after a deploy: the controller raises NotFound and Odoo answers with the
            # bare werkzeug exception, which never reaches _post_dispatch.
            "/web/assets/1/definitely-not-a-bundle-9c4e1b58.js",
        ):
            response = self.url_open(path, allow_redirects=False)
            self.assertGreaterEqual(response.status_code, 400, path)
            self.assertEqual(
                response.headers.get("Cache-Control"), "no-store", f"{path} {response.status_code} {dict(response.headers)}"
            )
            self.assertEqual(
                response.headers.get("Cloudflare-CDN-Cache-Control"), "no-cache, no-store", path
            )

    def test_08_error_helper_replaces_long_max_age_and_spares_success_and_redirects(self):
        # Tests [@ANCHOR: COMM_cloudflare_error_never_stored]
        for status in (400, 403, 404, 410, 429, 500, 503):
            response = Response(status=status)
            response.headers["Cache-Control"] = "max-age=1800"
            self.assertTrue(CloudflareIrHttp._cloudflare_error_never_stored(response), status)
            self.assertEqual(response.headers["Cache-Control"], "no-store", status)
        for status in (200, 301, 302, 304):
            response = Response(status=status)
            response.headers["Cache-Control"] = "max-age=600"
            self.assertFalse(CloudflareIrHttp._cloudflare_error_never_stored(response), status)
            self.assertEqual(response.headers["Cache-Control"], "max-age=600", status)
