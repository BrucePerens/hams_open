# -*- coding: utf-8 -*-
# Copyright © Bruce Perens K6BP. Licensed under the GNU Affero General Public License v3.0 or later (AGPL-3.0-or-later).
from odoo.addons.user_websites.models import res_users as res_users_module
import odoo
import odoo.tests
from odoo import fields
from odoo.tests import tagged
from odoo.addons.zero_sudo.tests.common import HamsHttpCase
from odoo.addons.user_websites.models import ham_gdpr_export_token as token_model
from odoo.addons.user_websites.models.ham_gdpr_export_token import (
    EXPORT_PAGE_ROWS,
    TOKEN_EXPIRY_MINUTES,
    GdprExportTokenRejected,
)
from odoo.exceptions import AccessError, UserError
from datetime import timedelta
import json

Token_hash = token_model.HamGdprExportToken._token_hash


@tagged("post_install", "-at_install")
class TestPrivacyGDPR(HamsHttpCase):

    def setUp(self):
        super(TestPrivacyGDPR, self).setUp()

        self.user_privacy = self.env["res.users"].create(
            {
                "name": "Privacy User",
                "login": "privacy_tester",
                "email": "privacy@example.com",
                "website_slug": "privacy-tester",
                "privacy_show_in_directory": True,
                "group_ids": [
                    (
                        6,
                        0,
                        [
                            self.env.ref("base.group_portal").id,
                            self.env.ref("user_websites.group_user_websites_user").id,
                        ],
                    )
                ],
            }
        )

        # Create some test data for the user
        self.page = self.env["website.page"].create(
            {
                "url": f"/{self.user_privacy.website_slug}",
                "name": "My Private Home",
                "type": "qweb",
                "arch": "<div>Sensitive Text</div>",
                "owner_user_id": self.user_privacy.id,
            }
        )

        blog = self.env["blog.blog"].search([("name", "=", "Community Blog")], limit=1)
        if not blog:
            blog = self.env["blog.blog"].create({"name": "Community Blog"})

        self.post = self.env["blog.post"].create(
            {
                "name": "My Journal",
                "blog_id": blog.id,
                "content": "Journal entry details.",
                "owner_user_id": self.user_privacy.id,
            }
        )
        self.env.flush_all()

    def test_01_data_portability_export(self):
        # [@ANCHOR: test_gdpr_export_api]

        # Tests [@ANCHOR: UX_GDPR_EXPORT]

        # Tests [@ANCHOR: COMM_privacy_export]
        """Verify the user can successfully download a JSON payload of their data."""
        self.authenticate(self.user_privacy.login, self.user_privacy.login)

        # Hit the export route
        self.env.flush_all()
        response = self.url_open(
            "/my/privacy/export",
            data={"csrf_token": odoo.http.Request.csrf_token(self)},
            method="POST",
        )

        self.assertEqual(
            response.status_code, 200, "The export route must return 200 OK."
        )
        self.assertIn(
            "application/json",
            response.headers.get("Content-Type", ""),
            "Response must be JSON formatted.",
        )
        self.assertIn(
            "attachment",
            response.headers.get("Content-Disposition", ""),
            "Response must prompt a file download.",
        )
        # A person's whole data export is never stored by a browser cache, a proxy or Cloudflare.
        self.assertEqual(response.headers.get("Cache-Control"), "private, no-store")

        # Parse the JSON response and assert data accuracy
        exported_data = json.loads(response.content)

        self.assertEqual(exported_data["user"]["name"], "Privacy User")

        # Check that the page was exported
        self.assertEqual(len(exported_data["pages"]), 1)
        self.assertEqual(exported_data["pages"][0]["name"], "My Private Home")

        # Check that blog was exported
        self.assertEqual(len(exported_data["blog_posts"]), 1)
        self.assertEqual(exported_data["blog_posts"][0]["name"], "My Journal")

        # Check that reports and appeals were exported (even if empty, keys must exist)
        self.assertIn("submitted_reports", exported_data)
        self.assertIn("appeals", exported_data)

    def test_01a0_export_includes_what_the_member_deleted_from_their_site(self):
        """owner_delete only archives a page or post (active False). The export used to search with the default
        active filter, so the member's own archived content was missing from their data export."""
        self.page.with_context(no_cow=True).write({"active": False, "deleted_by_owner": fields.Datetime.now()})
        self.post.write({"active": False, "deleted_by_owner": fields.Datetime.now()})
        self.env.flush_all()
        streamed = self.user_privacy._get_gdpr_streamed_keys()
        self.assertEqual([p["name"] for p in streamed["pages"]()], ["My Private Home"])
        self.assertEqual([p["name"] for p in streamed["blog_posts"]()], ["My Journal"])

    def test_01a1_export_includes_posts_the_member_wrote_on_a_group_blog(self):
        """A group's post is owned by the group (owner_user_id empty) and its author_id is the member who wrote it.
        The export used to list only owner_user_id posts, so what a member wrote for a group was missing."""
        other = self.env["res.users"].create({"name": "Other Writer", "login": "other_writer_gdpr", "email": "ow@example.com"})
        group = self.env["user.websites.group"].create({"name": "Export Group", "website_slug": "exportgrp"})
        blog = self.post.blog_id
        mine = self.env["blog.post"].create(
            {"name": "Group post by me", "blog_id": blog.id, "user_websites_group_id": group.id,
             "author_id": self.user_privacy.partner_id.id}
        )
        self.env["blog.post"].create(
            {"name": "Group post by other", "blog_id": blog.id, "user_websites_group_id": group.id,
             "author_id": other.partner_id.id}
        )
        self.env.flush_all()
        self.assertEqual((mine.author_id.id, mine.user_websites_group_id.id), (self.user_privacy.partner_id.id, group.id))
        names = [p["name"] for p in self.user_privacy._get_gdpr_streamed_keys()["blog_posts"]()]
        self.assertEqual(sorted(names), ["Group post by me", "My Journal"])
        self.assertTrue(mine.exists())

    def test_01a_export_zip_route_redirects_with_a_token(self):
        # [@ANCHOR: test_gdpr_export_zip_redirect]
        """/my/privacy/export.zip mints a token and redirects to the daemon's
        own download endpoint, per docs/proposals/GDPR_CSV_EXPORT.md -- this
        controller itself never streams the zip, it only hands off. The
        token itself travels via a short-lived cookie (2026-09-10
        hardening), never in the redirect URL's own query string."""
        # Tests [@ANCHOR: gdpr_export_token]

        # Tests [@ANCHOR: COMM_privacy_export_zip]
        self.authenticate(self.user_privacy.login, self.user_privacy.login)
        response = self.url_open(
            "/my/privacy/export.zip",
            data={"csrf_token": odoo.http.Request.csrf_token(self)},
            allow_redirects=False,
        )
        self.assertEqual(
            response.status_code, 303,
            "The export.zip route must redirect (Odoo's http redirect()), not serve the zip itself.",
        )
        # A GET (what another site can make the browser send) mints nothing; so does a POST without the CSRF token.
        self.assertEqual(self.url_open("/my/privacy/export.zip", allow_redirects=False).status_code, 405)
        self.assertEqual(
            self.url_open("/my/privacy/export.zip", data={"x": "1"}, allow_redirects=False).status_code, 400,
            "A POST without the CSRF token must be refused.",
        )
        self.assertIn('action="/my/privacy/export.zip"', self.url_open("/my/privacy").text)
        location = response.headers.get("Location", "")
        self.assertEqual(
            location, "/api/v1/gdpr_export/download",
            "The redirect URL must carry no token in its own query string.",
        )
        cookie = response.cookies.get("gdpr_export_token")
        self.assertTrue(cookie, "A real, non-empty token must be present in the handoff cookie.")
        token = cookie

        # The token this route minted must actually exist, be tied to this
        # user, and be unconsumed -- verified at the ORM level, not just
        # that the redirect URL has *a* token-shaped string in it. Read as
        # the real gdpr_export_service_internal account (the only identity
        # with read access to this model), not a blanket sudo().
        svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
            "user_websites.user_gdpr_export_service"
        )
        record = self.env["ham.gdpr.export.token"].with_user(svc_uid).search(
            [("token_hash", "=", Token_hash(token))], limit=1
        )
        self.assertTrue(record, "The minted token must exist as a real ham.gdpr.export.token row.")
        self.assertEqual(record.user_id, self.user_privacy)
        self.assertFalse(record.consumed)

    def test_01a2_a_member_can_mint_only_a_few_export_tokens_an_hour(self):
        # Tests [@ANCHOR: user_websites:COMM_create_for_current_user]
        """Every click of the export link mints a row, and the member's own session can repeat it for ever: a cap per
        member per hour keeps the table (and the daemon's Odoo calls) from being filled by one account."""
        env_as_user = self.env(user=self.user_privacy)
        for _ in range(token_model.MAX_TOKENS_PER_HOUR):
            env_as_user["ham.gdpr.export.token"].create_for_current_user()
        with self.assertRaises(UserError):
            env_as_user["ham.gdpr.export.token"].create_for_current_user()

    def test_01a2b_the_json_export_route_shares_the_hourly_limit(self):
        # Tests [@ANCHOR: user_websites:COMM_privacy_export]
        """The streamed JSON GET holds an Odoo worker for the whole download, so it counts against the same hourly
        limit as the ZIP link: once the limit is used up the route no longer streams the export."""
        env_as_user = self.env(user=self.user_privacy)
        for _ in range(token_model.MAX_TOKENS_PER_HOUR):
            env_as_user["ham.gdpr.export.token"].create_for_current_user()
        self.env.flush_all()
        self.authenticate(self.user_privacy.login, self.user_privacy.login)
        response = self.url_open("/my/privacy/export")
        self.assertNotIn("application/json", response.headers.get("Content-Type", ""))
        self.assertNotIn("attachment", response.headers.get("Content-Disposition", ""))

    def test_01a3_only_the_hash_of_a_token_is_stored(self):
        # Tests [@ANCHOR: user_websites:gdpr_token_hash]
        """The row holds the SHA-256 of the token, no column holds the token, and the token still works once."""
        env_as_user = self.env(user=self.user_privacy.id)
        token = env_as_user["ham.gdpr.export.token"].create_for_current_user()
        self.env.cr.execute("SELECT column_name FROM information_schema.columns WHERE table_name = 'ham_gdpr_export_token'")
        self.assertNotIn("token", [row[0] for row in self.env.cr.fetchall()])
        self.env.cr.execute("SELECT token_hash FROM ham_gdpr_export_token WHERE user_id = %s", (self.user_privacy.id,))
        stored = [row[0] for row in self.env.cr.fetchall()]
        self.assertIn(Token_hash(token), stored)
        self.assertNotIn(token, stored)
        svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid("user_websites.user_gdpr_export_service")
        self.assertEqual(self.env["ham.gdpr.export.token"].with_user(svc_uid)._consume(token), self.user_privacy)

    def test_01b_export_token_is_single_use(self):
        # Tests [@ANCHOR: user_websites:COMM_gdpr_token_consume]
        # [@ANCHOR: test_gdpr_export_token_single_use]

        # Tests [@ANCHOR: user_websites:COMM_create_for_current_user]

        # Tests [@ANCHOR: user_websites:COMM_gdpr_token_compute_name]
        """_consume() must refuse a second attempt against the same token --
        this is what makes the daemon-facing handoff token non-replayable."""
        env_as_user = self.env(user=self.user_privacy)
        token = env_as_user["ham.gdpr.export.token"].create_for_current_user()

        # Consumed the same way the real daemon does: as the
        # gdpr_export_service_internal service account, not a blanket
        # sudo() -- exercises the real access boundary, per MASTER_01.
        svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
            "user_websites.user_gdpr_export_service"
        )
        Token = self.env["ham.gdpr.export.token"].with_user(svc_uid)
        user = Token._consume(token)
        self.assertEqual(user, self.user_privacy)

        with self.assertRaises(odoo.exceptions.AccessError):
            Token._consume(token)

    def test_01c_export_token_rejects_unknown_token(self):
        # Tests [@ANCHOR: user_websites:COMM_gdpr_token_consume]
        # [@ANCHOR: test_gdpr_export_token_unknown_rejected]
        svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
            "user_websites.user_gdpr_export_service"
        )
        with self.assertRaises(odoo.exceptions.AccessError):
            self.env["ham.gdpr.export.token"].with_user(svc_uid)._consume("not-a-real-token")

    def test_01d_export_token_rejects_expired_token(self):
        # Tests [@ANCHOR: user_websites:COMM_gdpr_token_consume]
        # [@ANCHOR: test_gdpr_export_token_expiry]
        """A token older than TOKEN_EXPIRY_MINUTES must be refused even
        though it was never consumed -- the narrow expiry window is a real
        security property, not just a single-use guarantee."""
        svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
            "user_websites.user_gdpr_export_service"
        )
        Token = self.env["ham.gdpr.export.token"].with_user(svc_uid)
        record = Token.create({"user_id": self.user_privacy.id, "token_hash": Token_hash("an-old-token")})
        # create_date is an Odoo-managed magic column that a plain write()
        # silently ignores -- backdating it for real needs a direct SQL
        # UPDATE, matching how this codebase's other tests manipulate
        # magic columns when a real elapsed-time condition must be tested.
        stale = fields.Datetime.now() - timedelta(minutes=TOKEN_EXPIRY_MINUTES + 1)
        self.env.cr.execute(
            "UPDATE ham_gdpr_export_token SET create_date = %s WHERE id = %s",
            (stale, record.id),
        )
        record.invalidate_recordset(["create_date"])

        with self.assertRaises(odoo.exceptions.AccessError):
            Token._consume("an-old-token")

    def test_01g_vacuum_deletes_every_old_token_across_pages_and_keeps_recent_ones(self):
        # Tests [@ANCHOR: user_websites:gdpr_token_vacuum]
        # Tests [@ANCHOR: ir_cron_vacuum_gdpr_export_tokens]
        # [@ANCHOR: test_gdpr_token_vacuum]
        """Tokens were never deleted. The daily vacuum removes all those older than a day, even
        when they span several pages, and leaves a recent one alone."""
        svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
            "user_websites.user_gdpr_export_service"
        )
        Token = self.env["ham.gdpr.export.token"].with_user(svc_uid)
        self.safe_patch_object(token_model, "TOKEN_VACUUM_PAGE", 2)
        old = Token.create(
            [{"user_id": self.user_privacy.id, "token_hash": Token_hash(f"vacuum-old-{n}")} for n in range(5)]
        )
        recent = Token.create({"user_id": self.user_privacy.id, "token_hash": Token_hash("vacuum-recent")})
        stale = fields.Datetime.now() - timedelta(days=2)
        self.env.cr.execute(
            "UPDATE ham_gdpr_export_token SET create_date = %s WHERE id IN %s",
            (stale, tuple(old.ids)),
        )
        old.invalidate_recordset(["create_date"])

        Token._cron_vacuum_tokens()

        self.assertFalse(old.exists(), "Every old token must be deleted, across all pages.")
        self.assertTrue(recent.exists(), "A recent token must be kept.")

        Token._cron_vacuum_tokens()  # a second run finds nothing old and changes nothing
        self.assertTrue(recent.exists(), "A second run must keep the recent token.")

    def test_01g2_vacuum_with_no_old_tokens_deletes_nothing(self):
        # Tests [@ANCHOR: user_websites:gdpr_token_vacuum]
        svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid("user_websites.user_gdpr_export_service")
        Token = self.env["ham.gdpr.export.token"].with_user(svc_uid)
        Token._cron_vacuum_tokens()  # empty (or only recent): raises nothing
        recent = Token.create({"user_id": self.user_privacy.id, "token_hash": Token_hash("vacuum-only-recent")})
        Token._cron_vacuum_tokens()
        self.assertTrue(recent.exists())

    def test_01d2_every_token_rejection_is_the_distinct_error_the_daemon_matches(self):
        # Tests [@ANCHOR: user_websites:COMM_gdpr_token_rejected]
        """The export daemon answers "expired link" only for this class (Odoo's JSON-2 error answer names it), never for the
        service-account refusal or any other error. Unknown, used and expired tokens must all raise it, and it must still be
        an AccessError so existing callers that catch that keep working."""
        env_as_user = self.env(user=self.user_privacy)
        used = env_as_user["ham.gdpr.export.token"].create_for_current_user()
        svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
            "user_websites.user_gdpr_export_service"
        )
        Token = self.env["ham.gdpr.export.token"].with_user(svc_uid)
        Token._consume(used)
        with self.assertRaises(GdprExportTokenRejected):
            Token._consume(used)
        with self.assertRaises(GdprExportTokenRejected):
            Token._consume("not-a-real-token")

        record = Token.create({"user_id": self.user_privacy.id, "token_hash": Token_hash("an-old-token-2")})
        stale = fields.Datetime.now() - timedelta(minutes=TOKEN_EXPIRY_MINUTES + 1)
        self.env.cr.execute(
            "UPDATE ham_gdpr_export_token SET create_date = %s WHERE id = %s", (stale, record.id)
        )
        record.invalidate_recordset(["create_date"])
        with self.assertRaises(GdprExportTokenRejected):
            Token._consume("an-old-token-2")

        self.assertTrue(issubclass(GdprExportTokenRejected, AccessError))
        with self.assertRaises(AccessError) as caught:
            env_as_user["ham.gdpr.export.token"].consume_and_export("whatever")
        self.assertNotIsInstance(
            caught.exception, GdprExportTokenRejected,
            "The wrong-caller refusal is our fault, not a rejected link: it must not look like a token rejection.",
        )

    def test_01e_consume_and_export_materializes_data_and_streamed_keys(self):
        # Tests [@ANCHOR: user_websites:COMM_gdpr_consume_and_export]
        # Tests [@ANCHOR: user_websites:COMM_get_gdpr_streamed_keys]

        # [@ANCHOR: test_gdpr_consume_and_export_payload]
        """The one RPC entrypoint the daemon calls -- must return the same
        underlying data _get_gdpr_export_data()/_get_gdpr_streamed_keys()
        already produce, with streamed generators fully drained into
        JSON-serializable lists, and the token consumed as a side effect.
        Called the same way the real daemon calls it over RPC: as the
        gdpr_export_service_internal service account, not as the exporting
        user's own session and not via a blanket .sudo() -- consume_and_export
        is the one place that briefly assumes the more-privileged
        zero_sudo.gdpr_service_internal account (per its own docstring), and
        this test exercises that real boundary end to end."""
        env_as_user = self.env(user=self.user_privacy)
        token = env_as_user["ham.gdpr.export.token"].create_for_current_user()

        svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
            "user_websites.user_gdpr_export_service"
        )
        payload = self.env["ham.gdpr.export.token"].with_user(svc_uid).consume_and_export(token)

        self.assertIn("data", payload)
        self.assertEqual(
            payload["user_id"], self.user_privacy.id,
            "the daemon keys its one-export-per-user cap on this; without it every member behind the proxy shares one slot",
        )
        self.assertNotIn("streamed", payload, "no dataset rows may travel in the consume call")
        self.assertEqual(payload["data"]["user"]["name"], "Privacy User")
        # "pages" is one of _get_gdpr_streamed_keys()'s generator-backed keys: the consume call names it, and
        # export_page() delivers its rows.
        self.assertIn("pages", payload["streamed_keys"])
        rows = self.env["ham.gdpr.export.token"].with_user(svc_uid).export_page(token, "pages", 0)
        self.assertEqual(len(rows), 1)
        self.assertEqual(rows[0]["name"], "My Private Home")

        record = self.env["ham.gdpr.export.token"].with_user(svc_uid).search([("token_hash", "=", Token_hash(token))], limit=1)
        self.assertTrue(record.consumed, "consume_and_export must consume the token as a side effect.")

    def test_01g_export_page_is_bounded_and_complete(self):
        # Tests [@ANCHOR: user_websites:gdpr_export_user]
        # Tests [@ANCHOR: user_websites:gdpr_export_page]
        # [@ANCHOR: test_gdpr_export_page_is_bounded_and_complete]
        """A 100k-row dataset is delivered in pages of at most EXPORT_PAGE_ROWS, none lost or repeated, and the
        consume call carries none of the rows. A token never consumed, or an unknown key, reads nothing."""
        total = 100000
        Token = self.env["ham.gdpr.export.token"]

        def many_rows():
            return iter({"n": i} for i in range(total))

        env_as_user = self.env(user=self.user_privacy)
        token = env_as_user["ham.gdpr.export.token"].create_for_current_user()
        svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid("user_websites.user_gdpr_export_service")
        Svc = Token.with_user(svc_uid)

        with self.assertRaises(GdprExportTokenRejected):
            Svc.export_page(token, "pages", 0)

        users_cls = type(self.env["res.users"])
        base = users_cls._get_gdpr_streamed_keys
        self.safe_patch_object(
            users_cls, "_get_gdpr_streamed_keys", new=lambda rec: dict(base(rec), big=many_rows)
        )
        payload = Svc.consume_and_export(token)
        self.assertIn("big", payload["streamed_keys"])
        self.assertLess(len(json.dumps(payload)), 10000)

        seen = 0
        offset = 0
        while True:
            page = Svc.export_page(token, "big", offset)
            self.assertLessEqual(len(page), EXPORT_PAGE_ROWS)
            if page:
                self.assertEqual(page[0]["n"], offset)
            seen += len(page)
            offset += len(page)
            if len(page) < EXPORT_PAGE_ROWS:
                break
        self.assertEqual(seen, total)
        with self.assertRaises(GdprExportTokenRejected):
            Svc.export_page(token, "no_such_key", 0)

    def test_01g2_export_page_starts_a_generator_that_takes_start_at_the_offset(self):
        # Tests [@ANCHOR: user_websites:gdpr_export_page]
        """A generator that accepts `start` is asked for just the page, not re-run from row 0 for every page (the
        paging was quadratic for a 100k-row dataset)."""
        total = 5000
        produced = []

        def native_rows(start=0):
            for i in range(start, total):
                produced.append(i)
                yield {"n": i}

        Token = self.env["ham.gdpr.export.token"]
        token = self.env(user=self.user_privacy)["ham.gdpr.export.token"].create_for_current_user()
        svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid("user_websites.user_gdpr_export_service")
        Svc = Token.with_user(svc_uid)
        users_cls = type(self.env["res.users"])
        base = users_cls._get_gdpr_streamed_keys
        self.safe_patch_object(
            users_cls, "_get_gdpr_streamed_keys", new=lambda rec: dict(base(rec), big=native_rows)
        )
        Svc.consume_and_export(token)
        offset = 0
        while True:
            page = Svc.export_page(token, "big", offset)
            if page:
                self.assertEqual(page[0]["n"], offset)
            offset += len(page)
            if len(page) < EXPORT_PAGE_ROWS:
                break
        self.assertEqual(offset, total)
        self.assertLessEqual(len(produced), total + EXPORT_PAGE_ROWS, "each page must read only its own rows")

    def test_01f_consume_and_export_rejects_a_caller_that_is_not_the_daemon_service_account(self):
        # Tests [@ANCHOR: test_gdpr_consume_and_export_payload]
        """Hardening, 2026-09-10: consume_and_export is a public (non-
        underscore) @api.model method, reachable over RPC by any
        authenticated caller holding a valid API key -- not just the
        gdpr_csv_export daemon's own service account. Any other caller,
        even the token's own rightful owner calling it directly instead of
        through the daemon, must be refused regardless of whether the
        token itself is otherwise valid."""
        env_as_user = self.env(user=self.user_privacy)
        token = env_as_user["ham.gdpr.export.token"].create_for_current_user()

        with self.assertRaises(AccessError):
            env_as_user["ham.gdpr.export.token"].consume_and_export(token)

        # The token must still be valid/unconsumed after the rejected
        # attempt -- a caller that fails this authorization check must
        # never reach _consume() at all.
        svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
            "user_websites.user_gdpr_export_service"
        )
        record = self.env["ham.gdpr.export.token"].with_user(svc_uid).search([("token_hash", "=", Token_hash(token))], limit=1)
        self.assertFalse(record.consumed, "A rejected caller must not consume the token.")

    def test_02b_privacy_erased_public_page(self):
        """The erasure confirmation is public, static, and reflects nothing."""
        # [@ANCHOR: user_websites:test_privacy_erased_public_page]

        # Tests [@ANCHOR: user_websites:COMM_privacy_erased]
        self.authenticate(None, None)
        plain = self.url_open("/privacy/erased")
        self.assertEqual(plain.status_code, 200)
        self.assertIn("Your data has been erased", plain.text)
        self.assertIn("user_websites_erasure_confirmed", plain.text)
        probe = self.url_open(
            "/privacy/erased?login=%s&email=x@example.com&redirect=https://evil.example/"
            % self.user_privacy.login
        )
        self.assertEqual(probe.status_code, 200)
        # The site-wide layout embeds the current URL (escaped) in the report
        # form, so compare only this page's own content block.
        def content_block(html):
            start = html.index('id="user_websites_erasure_confirmed"')
            return html[start : html.index("Return to the home page", start)]

        self.assertEqual(
            content_block(plain.text),
            content_block(probe.text),
            "The confirmation content must not depend on any request input.",
        )
        for needle in (self.user_privacy.login, self.user_privacy.name, "evil.example"):
            self.assertNotIn(needle, content_block(probe.text))
            self.assertNotIn(needle, plain.text)
        self.assertEqual(
            self.url_open("/privacy/erased", allow_redirects=False).status_code, 200
        )

    def test_02c_privacy_erasing_public_page_says_it_continues_and_reflects_nothing(self):
        """The in-progress erasure page is public like /privacy/erased, differs from it, and reflects nothing."""
        # Tests [@ANCHOR: user_websites:COMM_privacy_erasing]
        self.authenticate(None, None)
        plain = self.url_open("/privacy/erasing", allow_redirects=False)
        self.assertEqual(plain.status_code, 200)
        self.assertIn('id="user_websites_erasure_continues"', plain.text)
        self.assertNotIn('id="user_websites_erasure_confirmed"', plain.text)
        probe = self.url_open(
            "/privacy/erasing?login=%s&email=x@example.com&redirect=https://evil.example/" % self.user_privacy.login,
            allow_redirects=False,
        )
        self.assertEqual(probe.status_code, 200)
        for needle in (self.user_privacy.login, self.user_privacy.name, "evil.example"):
            self.assertNotIn(needle, probe.text.split('id="user_websites_erasure_continues"', 1)[1].split("</div>", 1)[0])
        # A member signed in sees the same page; a POST without the CSRF token is refused, not served.
        self.authenticate(self.user_privacy.login, self.user_privacy.login)
        self.assertIn('id="user_websites_erasure_continues"', self.url_open("/privacy/erasing").text)
        self.assertEqual(self.url_open("/privacy/erasing", data={"x": "1"}).status_code, 400)

    def test_02a_erasure_panel_warns_of_the_permanent_ban(self):
        """The Right to Erasure panel says erasing means a permanent, irreversible ban, and no longer says ownership is anonymized."""
        # [@ANCHOR: user_websites:test_erasure_panel_ban_warning]
        self.authenticate(self.user_privacy.login, self.user_privacy.login)
        page = self.url_open("/my/privacy")
        self.assertEqual(page.status_code, 200)
        self.assertIn('id="user_websites_erasure_ban_warning"', page.text)
        self.assertIn("permanently banned from hams.com", page.text)
        self.assertIn("This is irreversible", page.text)
        self.assertNotIn("only your ownership of them is anonymized", page.text)
        erased = self.url_open("/privacy/erased")
        self.assertNotIn("only your ownership of them was anonymized", erased.text)
        self.assertIn("permanently banned from hams.com", erased.text)

    def test_02_right_to_erasure(self):
        """Verify the user can permanently hard-delete their authored content and opt-out of directories."""
        self.authenticate(self.user_privacy.login, self.user_privacy.login)

        # Ensure data exists initially
        self.assertTrue(self.page.exists())
        self.assertTrue(self.post.exists())
        self.assertTrue(self.user_privacy.privacy_show_in_directory)

        # Trigger Erasure
        # [@ANCHOR: test_gdpr_erasure_pages]

        # Tests [@ANCHOR: gdpr_sudo_erasure]

        # [@ANCHOR: test_gdpr_erasure_posts]

        # Tests [@ANCHOR: gdpr_sudo_erasure]

        # Tests [@ANCHOR: UX_GDPR_ERASURE]
        self.env.flush_all()
        response = self.url_open(
            "/my/privacy/delete_content",  # Tests [@ANCHOR: user_websites:COMM_privacy_delete_content]
            data={"csrf_token": odoo.http.Request.csrf_token(self)},
            method="POST",
        )

        self.assertEqual(response.status_code, 200)
        # The account is deactivated by the erasure, so the redirect must land
        # on the public confirmation page, not bounce to the login form.
        self.assertTrue(
            response.url.endswith("/privacy/erased"),
            "Erasure must redirect to the public confirmation page.",
        )
        self.assertIn("Your data has been erased", response.text)
        self.user_privacy.invalidate_recordset(["active"])
        self.assertFalse(
            self.user_privacy.active,
            "A fully-erased account must be deactivated, not just stripped of content.",
        )

        # Re-check the database to prove the records were unlinked
        self.assertFalse(
            self.page.exists(), "The user's website pages must be permanently deleted."
        )
        self.assertFalse(
            self.post.exists(), "The user's blog posts must be permanently deleted."
        )

        # Prove they were opted out of the directory
        self.user_privacy.invalidate_recordset(["privacy_show_in_directory"])
        self.assertFalse(
            self.user_privacy.privacy_show_in_directory,
            "User must be removed from the public directory.",
        )

    def test_erasure_keeps_group_posts_shown_as_former_member(self):
        # [@ANCHOR: user_websites:test_erasure_keeps_group_posts_shown_as_former_member]
        # Tests [@ANCHOR: user_websites:gdpr_erasure_group_post_author]
        other = self.env["res.users"].create({"name": "Other Writer", "login": "other_writer_erase", "email": "owe@example.com"})
        group = self.env["user.websites.group"].create({"name": "Erase Group", "website_slug": "erasegrp"})
        blog = self.post.blog_id
        mine = self.env["blog.post"].create(
            {"name": "Group post by me", "blog_id": blog.id, "user_websites_group_id": group.id,
             "author_id": self.user_privacy.partner_id.id}
        )
        theirs = self.env["blog.post"].create(
            {"name": "Group post by other", "blog_id": blog.id, "user_websites_group_id": group.id,
             "author_id": other.partner_id.id}
        )
        self.env.flush_all()
        self.user_privacy._execute_gdpr_erasure()
        mine.invalidate_recordset()
        theirs.invalidate_recordset()
        self.assertTrue(mine.exists(), "the group owns the post, so it stays")
        self.assertEqual(mine.author_id, self.env.ref("user_websites.partner_former_member"))
        self.assertEqual(mine.author_name, "Former member")
        self.assertEqual((mine.name, mine.user_websites_group_id), ("Group post by me", group))
        self.assertEqual(theirs.author_id, other.partner_id)

    def test_02f_erasure_removes_what_the_member_deleted_from_their_site_too(self):
        """owner_delete only archives a page or post (active False). Erasure used to search with the default
        active filter, so everything the member had deleted from view survived their erasure."""
        self.page.with_context(no_cow=True).write({"active": False, "deleted_by_owner": fields.Datetime.now()})
        self.post.write({"active": False, "deleted_by_owner": fields.Datetime.now()})
        page_id, post_id = self.page.id, self.post.id
        self.env.flush_all()
        self.user_privacy._execute_gdpr_erasure()
        self.env.invalidate_all()
        self.assertFalse(
            self.env["website.page"].with_context(active_test=False).search([("id", "=", page_id)]),
            "An archived page of the member must be erased too.",
        )
        self.assertFalse(
            self.env["blog.post"].with_context(active_test=False).search([("id", "=", post_id)]),
            "An archived post of the member must be erased too.",
        )

    def test_02b_account_is_deactivated_before_content_is_erased_in_batches(self):
        """Erasure commits its batches as it goes, so a failure part way used to leave a half-erased
        account that was still active. The account is now deactivated before the first batch."""
        seen = {}

        def failing_unlink(pages):
            seen["active"] = self.user_privacy.active
            raise ValueError("simulated failure part way through erasure")

        self.safe_patch_object(type(self.env["website.page"]), "unlink", new=failing_unlink)
        with self.assertRaises(ValueError):
            self.user_privacy._execute_gdpr_erasure()
        self.assertEqual(
            seen.get("active"), False,
            "The account must already be deactivated when the first batch is erased.",
        )

    def test_02c_a_failing_hook_leaves_a_marker_and_the_cron_finishes_the_erasure(self):
        # [@ANCHOR: user_websites:test_gdpr_erasure_run_marks_and_resumes]
        # Tests [@ANCHOR: user_websites:gdpr_erasure_run]
        # Tests [@ANCHOR: user_websites:cron_resume_gdpr_erasure]
        # Tests [@ANCHOR: user_websites:ir_cron_resume_gdpr_erasure]
        # Tests [@ANCHOR: user_websites:gdpr_erasure_pending_field]
        """A hook that raises leaves the account marked unfinished; the cron then completes the erasure."""
        page_model = type(self.env["website.page"])
        real_unlink = page_model.unlink

        def failing_unlink(pages):
            raise ValueError("simulated hook failure")

        with self.safe_patch_object_cm(page_model, "unlink", new=failing_unlink):
            self.assertFalse(self.user_privacy._gdpr_erasure_run())
        user = self.env["res.users"].with_context(active_test=False).browse(self.user_privacy.id)
        self.assertTrue(user.gdpr_erasure_pending, "A failed erasure must leave the marker set.")
        self.assertFalse(user.active)
        self.assertTrue(self.page.exists())

        self.assertEqual(page_model.unlink, real_unlink)
        self.env["res.users"]._cron_resume_gdpr_erasure()
        user.invalidate_recordset()
        self.assertFalse(user.gdpr_erasure_pending, "The re-run must clear the marker.")
        self.assertFalse(self.page.exists(), "The re-run must finish the erasure.")

    def test_02e_a_permanently_failing_erasure_stops_retrying_and_pages_once(self):
        # Tests [@ANCHOR: user_websites:gdpr_erasure_attempts_field]
        # Tests [@ANCHOR: user_websites:gdpr_note_erasure_failure]
        # Tests [@ANCHOR: user_websites:cron_resume_gdpr_erasure]
        """After GDPR_ERASURE_MAX_ATTEMPTS failures the cron skips the member and one pager incident is opened."""
        def failing_unlink(pages):
            raise ValueError("simulated permanent failure")

        reported = []
        self.safe_patch_object(
            res_users_module, "_report_unpublish_failure", new=lambda env, description, source=None: reported.append(source)
        )
        user = self.env["res.users"].with_context(active_test=False).browse(self.user_privacy.id)
        with self.safe_patch_object_cm(type(self.env["website.page"]), "unlink", new=failing_unlink):
            for _attempt in range(res_users_module.GDPR_ERASURE_MAX_ATTEMPTS + 3):
                self.env["res.users"]._cron_resume_gdpr_erasure() if user.gdpr_erasure_pending else self.user_privacy._gdpr_erasure_run()
                user.invalidate_recordset()
        self.assertEqual(user.gdpr_erasure_attempts, res_users_module.GDPR_ERASURE_MAX_ATTEMPTS)
        self.assertEqual(len(reported), 1, "The pager is told once, when the cron gives up.")
        self.assertTrue(user.gdpr_erasure_pending, "The marker stays so an operator can resume it.")

        user.with_env(self.env["zero_sudo.security.utils"]._get_service_env("zero_sudo.gdpr_service_internal")).write(
            {"gdpr_erasure_attempts": 0}
        )
        self.env["res.users"]._cron_resume_gdpr_erasure()
        user.invalidate_recordset()
        self.assertFalse(user.gdpr_erasure_pending, "Resetting the counter lets the cron finish the erasure.")
        self.assertEqual(user.gdpr_erasure_attempts, 0)

    def test_02d_the_member_is_told_the_erasure_continues_not_given_an_error(self):
        # Tests [@ANCHOR: user_websites:COMM_privacy_delete_content]
        # Tests [@ANCHOR: user_websites:COMM_privacy_erasing]
        # Tests [@ANCHOR: user_websites:gdpr_erasure_run]
        self.authenticate(self.user_privacy.login, self.user_privacy.login)
        self.env.flush_all()

        def failing_unlink(pages):
            raise ValueError("simulated hook failure")

        self.safe_patch_object(type(self.env["website.page"]), "unlink", new=failing_unlink)
        response = self.url_open(
            "/my/privacy/delete_content",
            data={"csrf_token": odoo.http.Request.csrf_token(self)},
            method="POST",
        )
        self.assertEqual(response.status_code, 200)
        self.assertIn("Your erasure is under way", response.text)

    # [@ANCHOR: user_websites:test_erasure_form_choices_reach_the_hook]
    def test_02e_erasure_form_choices_reach_the_hook(self):
        # Tests [@ANCHOR: user_websites:COMM_privacy_delete_content]
        # Tests [@ANCHOR: user_websites:gdpr_store_erasure_choices]
        """The fields posted with the erasure form are handed to `_gdpr_store_erasure_choices` for the signed-in member,
        before the erasure runs (an extension module stores its question's answer there)."""
        seen = []
        owner_model = type(self.env["res.users"])

        def record(users, choices):
            seen.append((users.id, choices, users.active))

        self.safe_patch_object(owner_model, "_gdpr_store_erasure_choices", new=record)
        self.authenticate(self.user_privacy.login, self.user_privacy.login)
        self.url_open(
            "/my/privacy/delete_content",
            data={"csrf_token": odoo.http.Request.csrf_token(self), "extra_choice": "keep"},
            method="POST",
        )
        self.assertEqual(seen, [(self.user_privacy.id, {"extra_choice": "keep"}, True)])

    def test_03_self_writeable_fields_idiom(self):
        # Tests [@ANCHOR: test_user_websites_self_writeable_fields]
        # Tests [@ANCHOR: user_websites:fn_users_self_writeable_fields]
        """
        MASTER_10 Identity & Access Control, section 2: a
        SELF_WRITEABLE_FIELDS override must be proven by an actual
        non-admin self-write, not just a list-membership check. Verify a
        standard portal user (not admin) can write their own
        privacy_show_in_directory preference via Odoo's native self-write
        bypass.
        """
        self.assertIn(
            "privacy_show_in_directory",
            self.env["res.users"].SELF_WRITEABLE_FIELDS,
        )
        self.user_privacy.with_user(self.user_privacy).write(
            {"privacy_show_in_directory": False}
        )
        self.assertFalse(self.user_privacy.privacy_show_in_directory)
