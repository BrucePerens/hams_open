# -*- coding: utf-8 -*-
# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
import psycopg2
from unittest.mock import MagicMock

import odoo

from odoo.exceptions import AccessError
from odoo.tools import mute_logger
from odoo.tests import tagged
from odoo.tests.common import get_db_name
from odoo.addons.zero_sudo.tests.real_transaction import RealTransactionCase
from odoo.addons.user_websites.models.website_page import redis_client
from odoo.addons.user_websites.models.res_users import (
    _async_unpublish_content,
    _report_unpublish_failure,
)
from odoo.addons.user_websites.models.user_websites_groups import (
    _async_unpublish_group_content,
)


@tagged("post_install", "-at_install")
class TestAuditEdgeCases(RealTransactionCase):
    """
    Advanced integration tests targeting edge cases discovered during
    the architectural audit of the user_websites module.
    """

    def setUp(self):
        super(TestAuditEdgeCases, self).setUp()

        service_account = self.env.ref("user_websites.user_websites_service_account", raise_if_not_found=False)
        if service_account:
            service_account.active = True

        # Prevent Cloudflare cache purge hooks from leaking queue records during tests and teardown
        self.safe_patch(
            "odoo.addons.cloudflare.models.purge_queue.CloudflarePurgeQueue.enqueue_urls",
            return_value=True,
        )
        self.safe_patch(
            "odoo.addons.cloudflare.models.purge_queue.CloudflarePurgeQueue.enqueue_tags",
            return_value=True,
        )

        self.test_user = self.env["res.users"].create(
            {
                "name": "Edge Case User",
                "login": "edgeuser",
                "email": "edge@example.com",
                "website_slug": "edgeuser",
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

    def test_01_gdpr_erasure_suspended_user(self):
        """
        Verify that a suspended user (whose content is unpublished and locked)
        can still legally exercise their Right to Erasure.
        """
        # 1. Create User Content
        page = self.env["website.page"].create(
            {
                "url": f"/{self.test_user.website_slug}",
                "name": "Home",
                "type": "qweb",
                "owner_user_id": self.test_user.id,
            }
        )

        # 2. Force a Suspension (3 Strikes)
        self.test_user.violation_strike_count = 3
        self.test_user.action_suspend_user_websites()
        self.assertTrue(self.test_user.is_suspended_from_websites)
        self.assertFalse(
            page.website_published, "Page should be unpublished by suspension."
        )

        # 3. Execute GDPR Erasure
        self.test_user._execute_gdpr_erasure()

        # 4. Verify permanent deletion
        self.assertFalse(
            page.exists(),
            "Suspended user content must be fully unlinked on GDPR erasure, not just unpublished.",
        )

    def test_01b_a_failed_erasure_keeps_its_committed_marker_through_the_rollback(self):
        # Tests [@ANCHOR: user_websites:gdpr_erasure_run]
        # Tests [@ANCHOR: user_websites:gdpr_note_erasure_failure]
        # Tests [@ANCHOR: user_websites:cron_resume_gdpr_erasure]
        """The committing path production runs: the marker and the attempt count survive the rollback of a failed run
        (read over a second database connection), and the cron then finishes and commits."""
        page = self.env["website.page"].create(
            {"url": "/edgeuser/kept", "name": "Kept", "type": "qweb", "owner_user_id": self.test_user.id}
        )
        self.assertFalse(self.env["zero_sudo.security.utils"]._is_test_mode())

        def committed_marker():
            with odoo.sql_db.db_connect(get_db_name()).cursor() as cr:
                cr.execute(  # audit-ignore-sql: test reads what is really committed
                    "SELECT active, gdpr_erasure_pending, gdpr_erasure_attempts FROM res_users WHERE id = %s",
                    (self.test_user.id,),
                )
                return cr.fetchone()

        def failing_unlink(pages):
            raise ValueError("simulated failure")

        with mute_logger("odoo.addons.user_websites.models.res_users"):
            with self.safe_patch_object_cm(type(self.env["website.page"]), "unlink", new=failing_unlink):
                self.assertFalse(self.test_user._gdpr_erasure_run())
        self.assertEqual(committed_marker(), (False, True, 1))
        self.assertTrue(page.exists())

        self.env["res.users"]._cron_resume_gdpr_erasure()
        self.assertEqual(committed_marker(), (False, False, 0))
        self.assertFalse(page.exists())

    def test_02_cron_batching_resumption(self):
        # [@ANCHOR: test_cron_batching_resumption]

        # Tests [@ANCHOR: ir_cron_send_weekly_digest]
        """
        Verify that the weekly digest cron successfully parses last_digest_id
        and resumes processing from the correct index.
        """
        # AST Verification Requirement (ADR-0059)
        self.env.ref("user_websites.ir_cron_send_weekly_digest")._trigger()
        # Ensure a clean state for the system parameter. (This used to set
        # "user_websites.last_digest_key", which is not a real key anywhere
        # in the production code -- blog_post.py always reads/writes
        # "last_digest_id" -- so this reset was silently a no-op and the
        # test only worked because the very next lines immediately
        # overwrite the real key anyway.)
        # See docs/bug_hunt_claims/.../acl_svc_infra_models.md.
        # blog_post.py itself does not write ir.config_parameter directly
        # under the service account (access_ir_config_parameter_svc is
        # not granted, being an over-broad ACL), so this fixture must go
        # through the same mediated, whitelisted path production code now
        # uses, or it would raise AccessError without the raw ACL.
        self.env["zero_sudo.security.utils"]._set_system_param(
            "user_websites.last_digest_id", "0"
        )

        blog = self.env["blog.blog"].search([("name", "=", "Community Blog")], limit=1)
        if not blog:
            blog = self.env["blog.blog"].create({"name": "Community Blog"})

        self.env["blog.post"].create(
            {
                "name": "Cron Test Post",
                "blog_id": blog.id,
                "owner_user_id": self.test_user.id,
                "is_published": True,
            }
        )

        # Simulate an interrupted batch by explicitly setting the last_digest_id to a high number
        self.env["zero_sudo.security.utils"]._set_system_param(
            "user_websites.last_digest_id", "999999"
        )

        # Run the cron method directly
        self.env["blog.post"].send_weekly_digest()

        # Because the id was set very high, the batching logic should skip them.
        # It should cleanly finish and reset the id to 0.
        final_key = self.env["zero_sudo.security.utils"]._get_system_param(
            "user_websites.last_digest_id"
        )
        self.assertEqual(
            final_key,
            "0",
            "Cron must safely reset the digest id to 0 after completing the remaining queue.",
        )
        self.env.ref("user_websites.ir_cron_send_weekly_digest")._trigger()

    @mute_logger("odoo.addons.user_websites.models.website_page", "odoo.sql_db")
    def test_03_service_account_tamper_resistance(self):
        """
        Verify that if the Zero-Sudo Service Account is tampered with (e.g., archived),
        the proxy ownership mixin fails closed securely.
        """
        svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
            "user_websites.user_websites_service_account"
        )
        svc_user = self.env["res.users"].browse(svc_uid)

        # Simulate an administrator accidentally archiving the crucial service account
        svc_user.active = False

        # The creation of a website.page utilizes the service account internally via with_user(svc_uid)
        # to bypass the strict Odoo base UI constraints. It must fail safely if the user is inactive.
        try:
            with self.assertRaises(
                Exception,
                msg="System must fail closed if the service account is disabled, denying record creation.",
            ):
                self.env["website.page"].with_user(self.test_user).create(
                    {
                        "url": f"/{self.test_user.website_slug}/fail-test",
                        "name": "Fail Page",
                        "website_id": self.test_user.website_id.id,
                        "owner_user_id": self.test_user.id,
                    }
                )
                self.env.flush_all()
        finally:
            # Restore the active state so subsequent tests don't fail!
            svc_user.active = True

    def test_04_bdd_ormcache_query_counting_slugs(self):
        # [@ANCHOR: test_slug_cache_invalidation]

        # Tests [@ANCHOR: slug_cache_invalidation]

        # Tests [@ANCHOR: slug_cache_invalidation_unlink]

        # Tests [@ANCHOR: edge_routing:COMM_mixin_get_record_by_slug]
        """
        BDD: Given ADR-0049 Cache Verification
        When resolving slugs repeatedly
        Then it MUST execute exactly 0 SQL queries from cache, and invalidation MUST trigger SQL.
        """
        user = self.env["res.users"].create(
            {"name": "Cache User", "login": "cache_user", "website_slug": "cacheuser"}
        )

        # 1. Prime the cache
        self.env["res.users"].get_record_by_slug("cacheuser")

        # 2. Verify 0 queries on hit. Plain monkeypatch rather than
        # patch.object(), since safe_patch_object() itself refuses to
        # mock a Cursor (matches the established pattern already used in
        # zero_sudo/tests/test_security_utils.py for the identical
        # "spy on cr.execute without disabling it" need).
        original_execute = self.env.cr.execute
        calls = []
        def fake_execute(query, params=None, log_exceptions=True):
            calls.append((query, params))
            return original_execute(query, params, log_exceptions)
        self.env.cr.execute = fake_execute
        try:
            self.env["res.users"].get_record_by_slug("cacheuser")
            for query, params in calls:
                self.assertNotIn("res_users", query)
        finally:
            self.env.cr.execute = original_execute

        # 3. Mutate the slug to trigger cache invalidation hook
        user.write({"website_slug": "newslug"})

        # 4. Verify cache was cleared (next call must execute SQL)
        user_id = self.env["res.users"].get_record_by_slug("newslug")
        self.assertEqual(
            user_id,
            user.id,
            "The new slug must resolve correctly, proving the cache was cleared.",
        )

        user.unlink()

    def test_05_bdd_ormcache_query_counting_group_slugs(self):
        # [@ANCHOR: test_group_slug_cache_invalidation]

        # Tests [@ANCHOR: group_slug_cache_invalidation]

        # Tests [@ANCHOR: group_slug_cache_invalidation_unlink]
        """
        BDD: Given ADR-0049 Cache Verification
        When resolving group slugs repeatedly
        Then it MUST execute exactly 0 SQL queries from cache, and invalidation MUST trigger SQL.
        """
        group = self.env["user.websites.group"].create(
            {"name": "Cache Group", "website_slug": "cachegroup"}
        )

        # 1. Prime the cache
        self.env["user.websites.group"].get_record_by_slug("cachegroup")

        # 2. Verify 0 queries on hit. Plain monkeypatch, same reasoning
        # as test_04's identical pattern above.
        original_execute = self.env.cr.execute
        calls = []
        def fake_execute(query, params=None, log_exceptions=True):
            calls.append((query, params))
            return original_execute(query, params, log_exceptions)
        self.env.cr.execute = fake_execute
        try:
            self.env["user.websites.group"].get_record_by_slug("cachegroup")
            for query, params in calls:
                self.assertNotIn("user_websites_group", query)
        finally:
            self.env.cr.execute = original_execute

        # 3. Trigger Invalidation
        group.write({"website_slug": "newcachegroup"})  # Tests [@ANCHOR: user_websites:COMM_group_write]

        # 4. Verify cache was cleared (next call must execute SQL)
        group_id = self.env["user.websites.group"].get_record_by_slug("newcachegroup")
        self.assertEqual(
            group_id,
            group.id,
            "The new group slug must resolve correctly, proving the cache was cleared.",
        )

        group.unlink()

    def _flush_page(self, name):
        return self.env["website.page"].create(
            {
                "url": f"/{self.test_user.website_slug}/{name}",
                "name": name,
                "type": "qweb",
                "owner_user_id": self.test_user.id,
            }
        )

    def _view_key(self, page_id):
        return f"views:{self.env.cr.dbname}:page:{page_id}"

    def test_06_cron_redis_flush_batching(self):
        # Tests [@ANCHOR: user_websites:website_page_flush_redis_view_counters]
        # [@ANCHOR: test_cron_redis_flush]

        # Tests [@ANCHOR: ir_cron_flush_view_counters]
        """
        BDD: Given real Redis counters (one with views, one already at zero)
        When _flush_redis_view_counters runs
        Then PostgreSQL gets the views, BOTH keys are gone from Redis (a key left at "0" was
        found again by every run and kept the cron re-triggering itself, ~500k runs a day on
        hams1, 2026-10), and a scan that finished does not call _trigger().
        """
        page = self._flush_page("redis-flush-test")
        zero_page = self._flush_page("redis-flush-zero")
        initial_views = page.view_count
        keys = [self._view_key(page.id), self._view_key(zero_page.id)]
        self.addCleanup(redis_client.delete, *keys)
        redis_client.set(keys[0], 42)
        redis_client.set(keys[1], 0)

        cron = self.env.ref("user_websites.ir_cron_flush_view_counters")
        mock_trigger = self.safe_patch_object(type(cron), "_trigger")
        self.env["website.page"]._flush_redis_view_counters()

        page.invalidate_recordset(["view_count"])
        self.assertEqual(page.view_count, initial_views + 42)
        self.assertEqual(redis_client.exists(*keys), 0, "drained and zero counters are removed from Redis")
        mock_trigger.assert_not_called()

        # The second run (what the cron did 500k times a day) finds nothing and triggers nothing.
        self.env["website.page"]._flush_redis_view_counters()
        mock_trigger.assert_not_called()
        page.invalidate_recordset(["view_count"])
        self.assertEqual(page.view_count, initial_views + 42)

    def test_06b_flush_walks_the_whole_scan_even_when_a_page_returns_nothing(self):
        # Tests [@ANCHOR: user_websites:website_page_flush_redis_view_counters]
        """A non-zero cursor with no keys (SCAN over a big keyspace) is not the end, and not a reason to re-trigger."""
        page = self._flush_page("redis-flush-walk")
        initial_views = page.view_count
        key = self._view_key(page.id)
        self.addCleanup(redis_client.delete, key)
        redis_client.set(key, 5)
        real_scan = redis_client.scan
        calls = []

        def scan(cursor=0, match=None, count=None):
            calls.append(cursor)
            if cursor == 0:
                return 7, []  # an empty page, more to come
            return real_scan(cursor=0, match=match, count=count)

        cron = self.env.ref("user_websites.ir_cron_flush_view_counters")
        mock_trigger = self.safe_patch_object(type(cron), "_trigger")
        self.safe_patch_object(redis_client, "scan", side_effect=scan)
        self.env["website.page"]._flush_redis_view_counters()

        self.assertEqual(calls, [0, 7], "the scan continued from the cursor it was given")
        page.invalidate_recordset(["view_count"])
        self.assertEqual(page.view_count, initial_views + 5)
        mock_trigger.assert_not_called()

    def test_06d_flush_counts_a_key_the_scan_returned_twice_once(self):
        # Tests [@ANCHOR: user_websites:website_page_flush_redis_view_counters]
        """Redis SCAN may return a key more than once; its views must be added to the page once."""
        page = self._flush_page("redis-flush-dup")
        initial_views = page.view_count
        key = self._view_key(page.id)
        self.addCleanup(redis_client.delete, key)
        redis_client.set(key, 5)
        self.safe_patch_object(redis_client, "scan", return_value=(0, [key, key]))
        self.env["website.page"]._flush_redis_view_counters()
        page.invalidate_recordset(["view_count"])
        self.assertEqual(page.view_count, initial_views + 5)

    def test_06c_a_full_batch_triggers_the_next_one_and_only_after_draining_something(self):
        # Tests [@ANCHOR: user_websites:website_page_flush_redis_view_counters]
        """ADR-0022: more keys than one run takes -> _trigger(); the chain ends because each run drains its batch."""
        pages = [self._flush_page(f"redis-flush-batch-{i}") for i in range(3)]
        keys = [self._view_key(p.id) for p in pages]
        self.addCleanup(redis_client.delete, *keys)
        for key in keys:
            redis_client.set(key, 1)
        cron = self.env.ref("user_websites.ir_cron_flush_view_counters")
        mock_trigger = self.safe_patch_object(type(cron), "_trigger")
        self.safe_patch_object(type(self.env["website.page"]), "_FLUSH_BATCH_KEYS", 2)

        runs = 0
        while redis_client.exists(*keys) and runs < 5:
            self.env["website.page"]._flush_redis_view_counters()
            runs += 1
        self.assertEqual(redis_client.exists(*keys), 0)
        self.assertLessEqual(runs, 3)
        self.assertTrue(mock_trigger.called, "a batch that filled up asked for another run")
        triggers_so_far = mock_trigger.call_count
        self.env["website.page"]._flush_redis_view_counters()
        self.assertEqual(mock_trigger.call_count, triggers_so_far, "nothing left, nothing triggered")

    def test_08_cron_pending_reports(self):
        # [@ANCHOR: COMM_test_cron_pending_reports]

        # Tests [@ANCHOR: ir_cron_notify_pending_reports]

        # Tests [@ANCHOR: user_websites:cron_notify_pending_reports]
        """
        Prove that the cron correctly summarizes pending reports and emails the admin,
        without crashing and using the correct template model.
        """
        self.env["content.violation.report"].create(
            {
                "target_url": "/test-pending",
                "description": "Test",
            }
        )

        self.env["content.violation.report"]._cron_notify_pending_reports()
        self.env.flush_all()

        abuse_email = (
            self.env["zero_sudo.security.utils"]._get_system_param(
                "user_websites.company_abuse_email"
            )
            or self.env.company.email
            or "admin@example.com"
        )
        mail = self.env["mail.mail"].search(
            [
                ("email_to", "ilike", abuse_email),
                ("subject", "ilike", "Action Required"),
            ],
            limit=1,
        )

        self.assertTrue(
            mail, "Cron MUST generate a summary email to the abuse email address."
        )
        self.assertIn("unhandled content violation reports", mail.body_html)

        self.env.ref("user_websites.ir_cron_notify_pending_reports")._trigger()
        template = self.env.ref(
            "user_websites.email_template_pending_violations_summary",
            raise_if_not_found=False,
        )
        if template:
            template.send_mail(self.env.company.id, force_send=False)  # audit-ignore-mail: Tested by [@ANCHOR: test_cron_pending_reports]

    # [@ANCHOR: user_websites:test_pending_summary_goes_only_to_the_abuse_address]
    def test_pending_summary_goes_only_to_the_abuse_address(self):
        # Tests [@ANCHOR: user_websites:pending_summary_mail_recipient]
        self.env.company.email = "company.general@example.test"
        self.env["ir.config_parameter"].set_param("user_websites.company_abuse_email", "abuse.desk@example.test")
        self.env["content.violation.report"].create({"target_url": "/test-summary", "description": "Test"})
        before = self.env["mail.mail"].search([], order="id desc", limit=1).id or 0
        self.env["content.violation.report"]._cron_notify_pending_reports()
        mail = self.env["mail.mail"].search([("id", ">", before), ("email_to", "=", "abuse.desk@example.test")])
        self.assertEqual(len(mail), 1)
        self.assertFalse(mail.recipient_ids, "the company's general address must not get a copy")

    def test_09_cron_pending_reports_ignores_out_of_scope_company(self):
        # Tests [@ANCHOR: user_websites:cron_notify_pending_reports]
        """
        The cron must iterate the service account's own granted company_ids,
        not EVERY company in the database (res.company.search([], limit=10000)),
        since a
        second, unrelated company in the DB would make it call .with_company()
        into a company the account has no access to -- raising an uncaught
        AccessError and aborting the whole run, including base.main_company's
        own already-processed notification. Prove that a second company
        the service account is NOT scoped to must not crash the cron, and
        base.main_company's own pending-report notification must still fire.
        """
        other_company = self.env["res.company"].create({"name": "Unrelated Co"})
        self.env["content.violation.report"].create(
            {
                "target_url": "/test-pending-scoped",
                "description": "Test",
            }
        )

        # Must not raise -- this is the regression this test guards against.
        self.env["content.violation.report"]._cron_notify_pending_reports()
        self.env.flush_all()

        svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
            "user_websites.user_websites_service_account"
        )
        svc_company_ids = self.env["res.users"].browse(svc_uid).company_ids.ids
        self.assertNotIn(
            other_company.id,
            svc_company_ids,
            "Test setup assumption broken: the unrelated company must NOT be in "
            "the service account's own company_ids, or this test isn't exercising "
            "the out-of-scope-company path at all.",
        )

        abuse_email = (
            self.env["zero_sudo.security.utils"]._get_system_param(
                "user_websites.company_abuse_email"
            )
            or self.env.company.email
            or "admin@example.com"
        )
        mail = self.env["mail.mail"].search(
            [
                ("email_to", "ilike", abuse_email),
                ("subject", "ilike", "Action Required"),
            ],
            limit=1,
        )
        self.assertTrue(
            mail,
            "base.main_company's own notification must still fire even though "
            "an out-of-scope company also exists in the database.",
        )

    def test_10_cron_pending_report_count_does_not_leak_across_companies(self):
        # Tests [@ANCHOR: user_websites:cron_notify_pending_reports]
        """
        content_violation_report_admin_rule must not
        grant the service account an unconditional [(1, '=', 1)]
        domain (shared with the Administrator group), which would OR-dominate
        content_violation_report_multi_company_rule's own company_id
        scoping. So a per-company .with_company(company) count() call meant
        to see only THAT company's "new" reports would actually count every
        company's reports, regardless of which one was named. Prove the
        service account's own count is genuinely company-scoped.
        """
        other_company = self.env["res.company"].create({"name": "Unrelated Co 2"})
        self.env["content.violation.report"].create(
            {
                "target_url": "/test-other-company-report",
                "description": "Belongs to a different company",
                "company_id": other_company.id,
            }
        )
        self.env["content.violation.report"].create(
            {
                "target_url": "/test-main-company-report",
                "description": "Belongs to base.main_company",
            }
        )
        self.env.flush_all()

        svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
            "user_websites.user_websites_service_account"
        )
        count = (
            self.env["content.violation.report"]
            .with_user(svc_uid)
            .with_company(self.env.company)
            .search_count([("state", "=", "new")])
        )
        self.assertEqual(
            count,
            1,
            "The service account's own per-company count must not include "
            "another company's reports -- if this is 2, the ir.rule fix "
            "regressed and the cross-company leak is back.",
        )

    def test_11_portal_user_cannot_read_another_companys_website_group(self):
        """
        See docs/bug_hunt_claims/.../acl_user_websites_group.md:
        user_websites_group_multi_company_rule must list
        more than base.group_user in its `groups`, since base.group_portal and
        base.group_public each carry their own read-only ACL row on this
        model (access_user_websites_group_user/_public). Per Odoo's "no
        matching group rule = fully unrestricted" default, that would leave both
        groups with unscoped, cross-company read of every user.websites.group
        record platform-wide -- including violation_strike_count and
        is_suspended_from_websites, internal moderation data, not just the
        public-directory-like name/slug. For portal: any
        authenticated portal user (a suspended website owner, an unrelated
        customer) could otherwise read another company's group data via an ordinary,
        already-reachable RPC call. Prove a plain portal user, a member of
        no group at all, can see only their own company's groups.
        """
        other_company = self.env["res.company"].create({"name": "Unrelated Co 3"})
        # Pass company_id explicitly rather than using with_company(other_company):
        # with_company() validates the ACTING user's own company_ids, which the
        # test-runner admin doesn't have other_company in, and raises "Access to
        # unauthorized or invalid companies." The field itself is a plain
        # Many2one with a default, not something this create() override
        # otherwise derives, so setting it directly in vals is equivalent and
        # avoids that unrelated validation (same pattern already used by
        # test_10_cron_pending_report_count_does_not_leak_across_companies above).
        other_company_group = self.env["user.websites.group"].create(
            {
                "name": "Other Company Secret Group",
                "website_slug": "other-company-secret-group",
                "violation_strike_count": 2,
                "is_suspended_from_websites": True,
                "company_id": other_company.id,
            }
        )
        self.env.flush_all()

        # Sanity check the fixture itself: if company_id didn't actually land
        # on the new record, the assertion below would pass for the wrong
        # reason (nothing would be excluded by any company-scoping rule,
        # correct or absent).
        self.assertEqual(
            other_company_group.company_id.id,
            other_company.id,
            "Test fixture error: the group was not actually created under "
            "the second company, so this test cannot exercise the "
            "cross-company rule at all.",
        )

        same_company_group = self.env["user.websites.group"].create(
            {
                "name": "Same Company Group",
                "website_slug": "same-company-group",
            }
        )
        self.env.flush_all()

        readable_ids = (
            self.env["user.websites.group"]
            .with_user(self.test_user)
            .search(
                [("id", "in", [other_company_group.id, same_company_group.id])]
            )
            .ids
        )
        self.assertEqual(
            readable_ids,
            [same_company_group.id],
            "A portal user must be able to read their own company's "
            "user.websites.group records but not another company's -- if "
            "the other company's record is included, the multi-company "
            "ir.rule fix regressed and the cross-tenant leak (including "
            "violation_strike_count/is_suspended_from_websites) is back; if "
            "neither record is included, the rule is over-filtering rather "
            "than correctly scoping.",
        )

    def test_async_unpublish_survives_non_psycopg2_exception(self):
        # Tests [@ANCHOR: user_websites:COMM_async_unpublish_group_content]
        # Tests [@ANCHOR: COMM_user_websites_async_unpublish_catch_all]
        """
        _async_unpublish_group_content() runs in a background thread
        whose Future is never awaited -- a non-psycopg2.Error exception
        (e.g. a real bug in env_svc handling, which happened once
        historically per the function's own comment) must not vanish
        silently; it must be logged and the function must return
        normally rather than propagate. Force a real non-psycopg2
        exception and prove both halves.
        """
        group = self.env["user.websites.group"].create({"name": "Async Unpublish Test Group"})

        mock_get_service_env = self.safe_patch(
            "odoo.addons.zero_sudo.models.security_utils.ZeroSudoSecurityUtils._get_service_env"
        )
        mock_get_service_env.side_effect = TypeError("simulated non-psycopg2 bug")

        with self.assertLogs("odoo.addons.user_websites.models.user_websites_groups", level="ERROR") as log_ctx:
            # Must not raise -- the whole point of the catch-all.
            _async_unpublish_group_content(self.env.cr.dbname, [group.id])

        self.assertTrue(
            any("crashed unexpectedly" in msg for msg in log_ctx.output),
            "A non-psycopg2 exception in the background unpublish task "
            "must be logged, not swallowed silently.",
        )

    def test_async_unpublish_survives_registry_acquisition_failure(self):
        # Tests [@ANCHOR: user_websites:COMM_async_unpublish_group_content]
        # Tests [@ANCHOR: COMM_user_websites_async_unpublish_registry_failure]
        """
        Registry(db_name) and registry.cursor() used to sit outside this
        function's own try/except entirely -- a failure acquiring either
        one crashed the background thread with ZERO log output at all,
        indistinguishable from the function never having been scheduled
        (found while investigating test_group_moderation.py::
        test_01_group_suspension's real timeout). Force a real failure
        with an invalid database name and prove it's logged, not silent.
        """
        with self.assertLogs("odoo.addons.user_websites.models.user_websites_groups", level="ERROR") as log_ctx:
            # Must not raise -- a nonexistent database name is a real,
            # unforced failure at Registry(db_name) itself.
            _async_unpublish_group_content("definitely_not_a_real_database_xyz", [1])

        self.assertTrue(
            any("failed to acquire a registry/cursor" in msg for msg in log_ctx.output),
            "A registry/cursor acquisition failure in the background "
            "unpublish task must be logged, not swallowed silently.",
        )

    def _recording_pager(self):
        """Replace the pager model lookup with a recorder; returns the recorder."""
        incidents = MagicMock()
        self.safe_patch(
            "odoo.addons.user_websites.models.res_users._pager_incident_model",
            return_value=incidents,
        )
        return incidents

    def test_async_unpublish_group_failure_opens_a_pager_incident(self):
        # Tests [@ANCHOR: user_websites:COMM_report_unpublish_failure]
        """A suspension whose group-content unpublish crashed leaves content published: an operator must see it."""
        group = self.env["user.websites.group"].create({"name": "Unpublish Incident Group"})
        incidents = self._recording_pager()
        mock_get_service_env = self.safe_patch(
            "odoo.addons.zero_sudo.models.security_utils.ZeroSudoSecurityUtils._get_service_env"
        )
        mock_get_service_env.side_effect = TypeError("simulated bug")

        with self.assertLogs("odoo.addons.user_websites.models.user_websites_groups", level="ERROR"):
            _async_unpublish_group_content(self.env.cr.dbname, [group.id])

        incidents.report_incident.assert_called_once()
        vals = incidents.report_incident.call_args.args[0]
        self.assertEqual(vals["source"], "User Websites: background unpublish")
        self.assertIn(str(group.id), vals["description"])

    def test_async_unpublish_user_failure_opens_a_pager_incident(self):
        # Tests [@ANCHOR: user_websites:COMM_report_unpublish_failure]
        """An AccessError while unpublishing a suspended member's content used to be only a warning."""
        incidents = self._recording_pager()
        mock_get_service_env = self.safe_patch(
            "odoo.addons.zero_sudo.models.security_utils.ZeroSudoSecurityUtils._get_service_env"
        )
        mock_get_service_env.side_effect = AccessError("simulated refusal")

        with self.assertLogs("odoo.addons.user_websites.models.res_users", level="ERROR"):
            _async_unpublish_content(self.env.cr.dbname, [self.test_user.id])

        incidents.report_incident.assert_called_once()
        self.assertIn(str(self.test_user.id), incidents.report_incident.call_args.args[0]["description"])

    def test_report_unpublish_failure_without_pager_duty_or_on_error_does_not_raise(self):
        # Tests [@ANCHOR: user_websites:COMM_report_unpublish_failure]
        # Tests [@ANCHOR: user_websites:COMM_unpublish_pager_incident_model]
        """No pager_duty: False (the log line is the signal). A failing pager: logged, False, never raised."""
        mock_model = self.safe_patch(
            "odoo.addons.user_websites.models.res_users._pager_incident_model", return_value=None
        )
        self.assertFalse(_report_unpublish_failure(self.env, "x"))
        mock_model.side_effect = AccessError("pager refused")
        with self.assertLogs("odoo.addons.user_websites.models.res_users", level="ERROR"):
            self.assertFalse(_report_unpublish_failure(self.env, "x"))

    def test_09_get_user_id_by_slug_resolves_via_the_content_routing_view(self):
        # Tests [@ANCHOR: user_websites:COMM_get_user_id_by_slug]

        # Tests [@ANCHOR: user_websites:COMM_content_routing_view_init]
        """_get_user_id_by_slug() is a real, direct raw-SQL resolver
        against user_websites_content_routing_view -- confirmed (grepped
        both repos) that nothing currently calls it; the generic
        edge.routing.mixin.get_record_by_slug() dispatch this module also
        relies on elsewhere does its own separate ORM search instead, not
        this method. Tested directly here as a genuinely reachable unit
        regardless of caller wiring, and flagged as dead/unwired code for
        a deliberate follow-up decision (wire it up, or remove it)."""
        user = self.env["res.users"].create(
            {
                "name": "Slug By Function User",
                "login": "slug_by_function_user",
                "website_slug": "slug-by-function-user",
            }
        )
        self.env.flush_all()

        resolved_id = self.env["res.users"]._get_user_id_by_slug(
            "slug-by-function-user"
        )
        self.assertEqual(resolved_id, user.id)

        self.assertFalse(
            self.env["res.users"]._get_user_id_by_slug("no-such-slug-at-all"),
            "An unknown slug must resolve to False, not raise or return a stale id.",
        )

    def test_10_action_mark_under_review_transitions_state(self):
        # Tests [@ANCHOR: user_websites:COMM_action_mark_under_review]
        """action_mark_under_review() had zero test coverage -- confirm
        it moves a fresh report into the 'under_review' state, the same
        way action_dismiss() already had proven coverage for 'dismissed'."""
        report = self.env["content.violation.report"].create(
            {
                "target_url": "/some/reported/url",
                "description": "Reported for review",
            }
        )
        self.assertEqual(report.state, "new")
        report.action_mark_under_review()
        self.assertEqual(report.state, "under_review")

    def test_11_async_unpublish_deactivates_the_suspended_members_blogs(self):
        # Tests [@ANCHOR: user_websites:COMM_async_unpublish_content]
        """A suspended member's blog containers go inactive, not only their pages and posts."""
        blog = self.env["blog.blog"].create({"name": "Suspended Blog", "owner_user_id": self.test_user.id})
        self.env.cr.commit()
        _async_unpublish_content(self.env.cr.dbname, [self.test_user.id])
        # The worker commits on its own cursor. This cursor's REPEATABLE READ snapshot may have started
        # before that (another module's post-commit query is enough), so end it to read the committed row.
        self.env.cr.rollback()
        self.env.invalidate_all()
        self.assertFalse(blog.with_context(active_test=False).active)

    def test_12_async_unpublish_key_error_is_logged_and_opens_a_pager_incident(self):
        # Tests [@ANCHOR: user_websites:COMM_report_unpublish_failure]
        """A KeyError/ValueError mid-unpublish leaves content published: it must be logged and paged."""
        incidents = self._recording_pager()
        mock_get_service_env = self.safe_patch(
            "odoo.addons.zero_sudo.models.security_utils.ZeroSudoSecurityUtils._get_service_env"
        )
        mock_get_service_env.side_effect = KeyError("simulated missing key")
        with self.assertLogs("odoo.addons.user_websites.models.res_users", level="ERROR") as log_ctx:
            _async_unpublish_content(self.env.cr.dbname, [self.test_user.id])
        self.assertTrue(any("Fatal error during background unpublish" in m for m in log_ctx.output))
        incidents.report_incident.assert_called_once()

    def test_12b_async_unpublish_database_error_is_logged_and_opens_a_pager_incident(self):
        # Tests [@ANCHOR: user_websites:COMM_report_unpublish_failure]
        """A deadlock or lock timeout mid-unpublish also leaves content published: it must be logged and paged too."""
        incidents = self._recording_pager()
        mock_get_service_env = self.safe_patch(
            "odoo.addons.zero_sudo.models.security_utils.ZeroSudoSecurityUtils._get_service_env"
        )
        mock_get_service_env.side_effect = psycopg2.errors.DeadlockDetected("simulated deadlock")
        with self.assertLogs("odoo.addons.user_websites.models.res_users", level="ERROR") as log_ctx:
            _async_unpublish_content(self.env.cr.dbname, [self.test_user.id])
        self.assertTrue(any("Fatal error during background unpublish" in m for m in log_ctx.output))
        incidents.report_incident.assert_called_once()

    def test_13_async_unpublish_without_the_provisioner_logs_and_does_nothing(self):
        # Tests [@ANCHOR: user_websites:COMM_async_unpublish_content]
        """With no sys_provisioner the task must log, touch nothing, and still release its cursor."""
        fake_cr = MagicMock()
        fake_cr.fetchone.return_value = None
        fake_registry = MagicMock()
        fake_registry.cursor.return_value = fake_cr
        self.safe_patch("odoo.addons.user_websites.models.res_users.Registry", return_value=fake_registry)
        with self.assertLogs("odoo.addons.user_websites.models.res_users", level="ERROR") as log_ctx:
            _async_unpublish_content("anydb", [self.test_user.id])
        self.assertTrue(any("sys_provisioner is missing" in m for m in log_ctx.output))
        fake_cr.close.assert_called_once()

    def test_14_group_write_keeps_the_real_cause_of_an_unrelated_integrity_error(self):
        # Tests [@ANCHOR: user_websites:COMM_group_write]
        """A non-slug constraint failure must not be relabelled as a slug problem."""
        group = self.env["user.websites.group"].create({"name": "FK Guard Group"})
        with self.assertRaises(psycopg2.IntegrityError):
            group.write({"odoo_group_id": 999999999})
            self.env.flush_all()
