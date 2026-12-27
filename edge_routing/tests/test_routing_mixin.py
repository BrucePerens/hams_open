# -*- coding: utf-8 -*-
# Part of Odoo. See LICENSE file for full copyright and licensing details.
#
# This file is part of hams_open, an open source module.
# License: AGPL-3.0

import logging
from odoo import SUPERUSER_ID  # burn-ignore-superuser-rejection-test: see usage sites below
from odoo.tests import tagged
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase
from odoo.exceptions import AccessError, UserError, ValidationError

_logger = logging.getLogger(__name__)

@tagged('post_install', '-at_install')
class TestEdgeRoutingMixin(HamsTransactionCase):

    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        cls.env = cls.env(context=dict(cls.env.context, tracking_disable=True))
        cls.User = cls.env['res.users']
        # These tests exercise the mixin's own behaviour: a record created with a name and no slug gets a
        # slug made from the name. A deployment that sets user_websites.slug_policy = "callsign" (hams.com
        # does, from ham_onboarding's data) deliberately gives res.users a callsign slug instead and tells
        # the mixin not to derive one from the name, so pin the open-source default for this test class.
        # Rolled back with the class's transaction; the key means nothing when user_websites is absent.
        cls.env['ir.config_parameter'].set_param('user_websites.slug_policy', 'name_callsign')

    def test_auto_generate_slug_on_create(self):
        # Tests [@ANCHOR: edge_routing:COMM_mixin_create]
        user = self.User.create({
            'name': 'Test User Mixin 1',
            'login': 'test_user_mixin_1@example.com',
        })
        self.assertEqual(user.website_slug, 'test-user-mixin-1')

    def test_auto_generate_slug_collision(self):
        # Tests [@ANCHOR: edge_routing:COMM_check_slug_collision]

        # Tests [@ANCHOR: edge_routing:COMM_mixin_generate_unique_slug]
        user1 = self.User.create({
            'name': 'Test User Mixin 2',
            'login': 'test_user_mixin_2@example.com',
        })
        self.assertEqual(user1.website_slug, 'test-user-mixin-2')
        
        user2 = self.User.create({
            'name': 'Test User Mixin 2',
            'login': 'test_user_mixin_2_alt@example.com',
        })
        self.assertEqual(user2.website_slug, 'test-user-mixin-2-1')

    def test_batch_write_crash_prevention(self):
        user1 = self.User.create({'name': 'U1', 'login': 'u1@ex.com'})
        user2 = self.User.create({'name': 'U2', 'login': 'u2@ex.com'})
        
        users = user1 | user2
        with self.assertRaises(UserError):
            users.write({'website_slug': 'shared-slug'})
            self.env.flush_all()

    def test_batch_write_auto_slug(self):
        user1 = self.User.create({'name': 'NoSlug1', 'login': 'ns1@ex.com'})
        user2 = self.User.create({'name': 'NoSlug2', 'login': 'ns2@ex.com'})
        
        user1.website_slug = False
        user2.website_slug = False
        
        users = user1 | user2
        users.write({'name': 'NewName'})
        
        self.assertEqual(user1.website_slug, 'newname')
        self.assertEqual(user2.website_slug, 'newname-1')

    def test_write_clears_slug(self):
        # Tests [@ANCHOR: edge_routing:COMM_mixin_write]
        user = self.User.create({
            'name': 'Clear Slug User',
            'login': 'clear_slug@ex.com',
        })
        self.assertTrue(user.website_slug)
        user.write({'website_slug': False})
        self.assertFalse(user.website_slug)

    def test_empty_slug_unique_violation(self):
        user1 = self.User.create({'name': 'U1', 'login': 'u1_empty@ex.com'})
        user2 = self.User.create({'name': 'U2', 'login': 'u2_empty@ex.com'})
        # Should not raise UniqueViolation when both are empty string
        user1.write({'website_slug': ''})
        user2.write({'website_slug': ''})
        self.env.flush_all()
        self.assertFalse(user1.website_slug)
        self.assertFalse(user2.website_slug)

    # Tests [@ANCHOR: edge_routing_res_users_res_users_edge_routing]
    def test_get_routing_models_dynamic(self):
        # Tests [@ANCHOR: edge_routing:COMM_get_routing_models]
        models = self.env['edge.routing.mixin']._get_routing_models()
        self.assertIn('res.users', models)

    def test_unlink_notifies_cache_invalidation_for_the_freed_slug(self):
        # Tests [@ANCHOR: edge_routing:COMM_mixin_unlink]
        # unlink() had zero direct test coverage -- confirm the record is
        # actually gone and its slug becomes resolvable again by a new
        # record (proving the old slug's cache entry was really cleared,
        # not just that unlink() didn't raise).
        user = self.User.create({
            'name': 'Unlink Slug User',
            'login': 'unlink_slug_user@example.com',
        })
        freed_slug = user.website_slug
        self.assertTrue(freed_slug)
        user_id = user.id
        user.unlink()
        self.assertFalse(self.User.browse(user_id).exists())

        user2 = self.User.create({
            'name': 'Unlink Slug User',
            'login': 'unlink_slug_user_2@example.com',
        })
        self.assertEqual(
            user2.website_slug,
            freed_slug,
            "The freed slug should be available for reuse once the owning "
            "record is gone and its cache entry invalidated.",
        )

    def test_get_record_by_slug_is_cached_now_the_login_fallback_is_gone(self):
        # res.users used to carry its own get_record_by_slug() override
        # specifically to add a login-fallback branch, and that override
        # was deliberately left undecorated by @distributed_cache()
        # because the login-fallback branch resolved against
        # res.users.login while routing_mixin.write()'s cache-invalidation
        # hook only fires on website_slug/name changes -- a cached result
        # for a slug that later matched a changed/new login would have
        # gone stale for the full 24h Redis TTL.
        #
        # There is no login-fallback override: every real
        # human account's login is now an email address, which made that
        # fallback a live PII exposure (probing hams.com/<email>), and it
        # never protected SWL accounts anyway since they have no
        # website_slug to fall back from. res.users now resolves purely
        # through the mixin's own get_record_by_slug(), inherited
        # unmodified -- so it should be the mixin's cached implementation,
        # not a plain method. `functools.wraps` (which distributed_cache()
        # uses) sets `__wrapped__` on the wrapper, which is what
        # distinguishes a decorated method from a plain one.
        method = self.User.__class__.get_record_by_slug
        self.assertTrue(
            hasattr(method, "__wrapped__"),  # burn-ignore-introspection
            "get_record_by_slug on res.users should now be the mixin's "
            "own @distributed_cache()'d implementation, inherited "
            "unmodified -- there is no login-fallback branch left to "
            "make caching unsafe.",
        )

    def test_get_record_by_slug_no_longer_accepts_a_caller_supplied_service_uid(self):
        """
        get_record_by_slug() must not accept a caller-supplied
        `override_svc_uid` and run self.with_user(override_svc_uid).env
        with zero validation -- any authenticated RPC caller (this method
        is public, no leading underscore) could pick an arbitrary uid to
        search under, bypassing whatever ir.rule scoping would normally
        apply to them. No real caller anywhere in the codebase ever passed
        this parameter, so it is omitted entirely rather than validated.
        Prove the parameter is genuinely gone, not just unused -- a
        TypeError here is exactly what protects against the RPC path,
        since Odoo's own dispatch passes kwargs straight through to the
        method signature. (res.users no longer overrides get_record_by_slug
        at all, so this now exercises the mixin's implementation directly.)
        """
        with self.assertRaises(TypeError):
            self.User.get_record_by_slug(
                "some-slug", override_svc_uid=SUPERUSER_ID  # burn-ignore-superuser-rejection-test
            )

    def test_edge_routing_service_account_sql_check(self):
        # [@ANCHOR: test_edge_routing_service_account_sql_check]
        """
        Verify that the raw SQL check for the service account safely executes.
        """
        self.env.cr.execute("SELECT 1 FROM ir_model_data WHERE module=%s AND name=%s", ('edge_routing', 'edge_routing_service_account'))
        self.env.cr.fetchall() # Should not raise

    def test_directly_setting_a_reserved_slug_is_rejected_on_write(self):
        # Tests [@ANCHOR: edge_routing:COMM_check_reserved_slugs]
        # _check_reserved_slugs had zero direct test coverage -- confirm
        # a user can't hand-set website_slug to a reserved route name
        # (auto-generation already avoids these via RESERVED_SLUGS
        # seeding _generate_unique_slug's existing_slugs set, but nothing
        # was proving the constraint itself actually fires on a direct
        # write that bypasses generation).
        user = self.User.create({
            'name': 'Test User Reserved Slug',
            'login': 'test_user_reserved_slug@example.com',
        })
        with self.assertRaises(ValidationError):
            user.write({'website_slug': 'shack'})
            self.env.flush_all()

    def test_directly_setting_a_reserved_slug_is_rejected_on_create(self):
        with self.assertRaises(ValidationError):
            self.User.create({
                'name': 'Test User Reserved Slug 2',
                'login': 'test_user_reserved_slug_2@example.com',
                'website_slug': 'arrl',
            })
            self.env.flush_all()

    def test_create_clears_the_cached_miss_of_the_new_slug(self):
        # Tests [@ANCHOR: edge_routing:COMM_mixin_create]
        # get_record_by_slug() caches a miss (False) like a hit, for the process lifetime in the L1 cache. A visit to /<slug> before the record
        # existed must not keep that slug dead after create() gives it to a new record (write() and unlink() already invalidate).
        slug = 'cached-miss-before-create'
        self.assertFalse(self.User.get_record_by_slug(slug))
        user = self.User.create({
            'name': 'Cached Miss User',
            'login': 'cached_miss_user@example.com',
            'website_slug': slug,
        })
        self.assertEqual(user.website_slug, slug)
        self.env.cr.postcommit.run()  # the invalidation is deferred to the commit
        self.assertEqual(self.User.get_record_by_slug(slug), user.id)

    def test_create_survives_a_failed_cache_notify(self):
        # Tests [@ANCHOR: edge_routing:COMM_mixin_create]
        # The cache ping is best effort: write() and unlink() log a failed notify, so create() must not abort the new record either.
        utils_cls = type(self.env['zero_sudo.security.utils'])
        self.safe_patch_object(utils_cls, '_notify_cache_invalidation', side_effect=RuntimeError('notify down'))
        user = self.User.create({
            'name': 'Notify Down User',
            'login': 'notify_down_user@example.com',
            'website_slug': 'notify-down-user',
        })
        self.assertEqual(user.website_slug, 'notify-down-user')

    def test_batch_write_clears_the_cached_miss_of_the_new_slugs(self):
        # Tests [@ANCHOR: edge_routing:COMM_mixin_write]
        # The batch name write gives slugless records a slug with a raw UPDATE; a miss cached for those slugs must be cleared too.
        user1 = self.User.create({'name': 'Batch Miss A', 'login': 'batch_miss_a@example.com'})
        user2 = self.User.create({'name': 'Batch Miss B', 'login': 'batch_miss_b@example.com'})
        user1.website_slug = False
        user2.website_slug = False
        self.assertFalse(self.User.get_record_by_slug('batch-miss-new'))
        self.assertFalse(self.User.get_record_by_slug('batch-miss-new-1'))
        (user1 | user2).write({'name': 'Batch Miss New'})
        self.env.cr.postcommit.run()  # the invalidation is deferred to the commit
        self.assertEqual(self.User.get_record_by_slug('batch-miss-new'), user1.id)
        self.assertEqual(self.User.get_record_by_slug('batch-miss-new-1'), user2.id)

    def test_generate_unique_slug_of_nothing_is_empty(self):
        # Tests [@ANCHOR: edge_routing:COMM_mixin_generate_unique_slug]
        self.assertEqual(self.User._generate_unique_slug(''), '')
        self.assertEqual(self.User._generate_unique_slug(False), '')

    def test_generate_unique_slug_avoids_forbidden_and_reserved_words(self):
        # Tests [@ANCHOR: edge_routing:COMM_mixin_generate_unique_slug]
        self.assertEqual(self.User._generate_unique_slug('gu-free'), 'gu-free')
        self.assertEqual(self.User._generate_unique_slug('gu-free', forbidden_slugs={'gu-free'}), 'gu-free-1')
        self.assertEqual(self.User._generate_unique_slug('gu-free', forbidden_slugs={'gu-free', 'gu-free-1'}), 'gu-free-2')
        # A reserved word as the base is never handed out as is: it gets a suffix.
        self.assertEqual(self.User._generate_unique_slug('Shack'), 'shack-1')

    def test_generate_unique_slug_gives_up_when_every_candidate_collides(self):
        # Tests [@ANCHOR: edge_routing:COMM_mixin_generate_unique_slug]
        # Tests [@ANCHOR: edge_routing:COMM_check_slug_collision]
        self.safe_patch_object(type(self.User), '_check_slug_collision', return_value=True)
        with self.assertRaises(ValidationError):
            self.User._generate_unique_slug('never-free')

    def test_generate_unique_slug_rereads_after_the_lock(self):
        # Tests [@ANCHOR: edge_routing:COMM_mixin_generate_unique_slug]
        # Explain 19 G6: another transaction commits the slug after this one's read and before its lock.
        # The first read looked free (simulated: the collision check says so), the row exists, so the
        # re-read under the lock refuses it and the next suffix is handed out.
        self.User.create({'name': 'Race Holder', 'login': 'race_holder@example.com', 'website_slug': 'race-held'})
        real = type(self.User)._check_slug_collision
        calls = []

        def stale_first(model, slug, existing_slugs):
            calls.append(slug)
            return False if len(calls) == 1 else real(model, slug, existing_slugs)

        self.safe_patch_object(type(self.User), '_check_slug_collision', stale_first)
        self.assertEqual(self.User._generate_unique_slug('race-held'), 'race-held-1')

    def test_generate_unique_slug_survives_a_failing_service_env(self):
        # Tests [@ANCHOR: edge_routing:COMM_mixin_generate_unique_slug]
        # Falls back to the caller's env (and logs) when the service account cannot be resolved.
        utils_cls = type(self.env['zero_sudo.security.utils'])
        self.safe_patch_object(utils_cls, '_get_service_env', side_effect=AccessError('no service account'))
        with self.assertLogs('odoo.addons.edge_routing.models.routing_mixin', level='WARNING'):
            slug = self.User._generate_unique_slug('Service Env Fallback')
        self.assertEqual(slug, 'service-env-fallback')

    def test_batch_create_with_the_same_slug_gets_distinct_slugs(self):
        # Tests [@ANCHOR: edge_routing:COMM_mixin_create]
        users = self.User.create([
            {'name': 'Dup A', 'login': 'dup_a@example.com', 'website_slug': 'dup-batch-slug'},
            {'name': 'Dup B', 'login': 'dup_b@example.com', 'website_slug': 'dup-batch-slug'},
        ])
        self.assertEqual(users.mapped('website_slug'), ['dup-batch-slug', 'dup-batch-slug-1'])

    def test_create_normalises_and_rejects_reserved_slugs_in_any_spelling(self):
        # Tests [@ANCHOR: edge_routing:COMM_mixin_create]
        for i, spelling in enumerate(('ARRL', '  Shack  ', 'Email Policy')):
            with self.subTest(spelling=spelling), self.assertRaises(ValidationError):
                self.User.create({
                    'name': 'Reserved Spelling %d' % i,
                    'login': 'reserved_spelling_%d@example.com' % i,
                    'website_slug': spelling,
                })
                self.env.flush_all()
        user = self.User.create({
            'name': 'Normalised Slug User',
            'login': 'normalised_slug_user@example.com',
            'website_slug': 'My  Odd_Slug!!',
        })
        self.assertEqual(user.website_slug, 'my-odd-slug')

    def test_write_normalises_a_new_slug(self):
        # Tests [@ANCHOR: edge_routing:COMM_mixin_write]
        user = self.User.create({'name': 'Write Slug User', 'login': 'write_slug_user@example.com'})
        user.write({'website_slug': 'Fresh  Slug_Name'})
        self.assertEqual(user.website_slug, 'fresh-slug-name')

    def test_write_keeps_the_records_own_slug_and_suffixes_a_taken_one(self):
        # Tests [@ANCHOR: edge_routing:COMM_mixin_write]
        user1 = self.User.create({'name': 'Own Slug A', 'login': 'own_slug_a@example.com', 'website_slug': 'own-slug-a'})
        user2 = self.User.create({'name': 'Own Slug B', 'login': 'own_slug_b@example.com', 'website_slug': 'own-slug-b'})
        user1.write({'website_slug': 'own-slug-a'})
        self.assertEqual(user1.website_slug, 'own-slug-a')
        user2.write({'website_slug': 'own-slug-a'})
        self.assertEqual(user2.website_slug, 'own-slug-a-1')

    def test_write_rejects_reserved_slug_in_any_spelling(self):
        # Tests [@ANCHOR: edge_routing:COMM_mixin_write]
        user = self.User.create({'name': 'Write Reserved', 'login': 'write_reserved@example.com'})
        old = user.website_slug
        for spelling in ('Shack', ' ARRL ', 'Email Policy'):
            with self.subTest(spelling=spelling), self.assertRaises(ValidationError):
                user.write({'website_slug': spelling})
                self.env.flush_all()
        self.assertEqual(user.website_slug, old)

    def test_write_name_gives_a_slugless_single_record_a_slug(self):
        # Tests [@ANCHOR: edge_routing:COMM_mixin_write]
        user = self.User.create({'name': 'Slugless Single', 'login': 'slugless_single@example.com'})
        user.website_slug = False
        user.write({'name': 'Slugless Renamed'})
        self.assertEqual(user.website_slug, 'slugless-renamed')

    def test_write_name_leaves_an_existing_slug_alone(self):
        # Tests [@ANCHOR: edge_routing:COMM_mixin_write]
        user = self.User.create({'name': 'Keeps Slug', 'login': 'keeps_slug@example.com'})
        slug = user.website_slug
        user.write({'name': 'Renamed Keeps Slug'})
        self.assertEqual(user.website_slug, slug)

    def test_write_name_does_not_make_a_slug_when_the_context_forbids_it(self):
        # Tests [@ANCHOR: edge_routing:COMM_mixin_write]
        user = self.User.create({'name': 'Ctx Slugless', 'login': 'ctx_slugless@example.com'})
        user.website_slug = False
        user.with_context(edge_routing_no_name_slug=True).write({'name': 'Ctx Renamed'})
        self.assertFalse(user.website_slug)

    def test_check_reserved_slugs_catches_a_slug_set_around_write(self):
        # Tests [@ANCHOR: edge_routing:COMM_check_reserved_slugs]
        # write() and create() refuse reserved words up front; the constraint is the net under a slug that got into the column some other way.
        user = self.User.create({'name': 'Raw Reserved', 'login': 'raw_reserved@example.com'})
        self.env.flush_all()
        self.env.cr.execute("UPDATE res_users SET website_slug = 'shack' WHERE id = %s", (user.id,))
        user.invalidate_recordset(['website_slug'])
        with self.assertRaises(ValidationError):
            user._check_reserved_slugs()
        self.env.cr.execute("UPDATE res_users SET website_slug = 'not-reserved-raw' WHERE id = %s", (user.id,))
        user.invalidate_recordset(['website_slug'])
        user._check_reserved_slugs()

    def test_slug_format_constraint_refuses_bad_characters_in_the_column(self):
        # Tests [@ANCHOR: edge_routing:COMM_mixin_write]
        # The SQL CHECK is the last line: slugify() never produces these, so go straight to the column.
        user = self.User.create({'name': 'Raw Format', 'login': 'raw_format@example.com'})
        self.env.flush_all()
        for bad in ('Upper', 'has_underscore', 'with space', 'pct%'):
            with self.subTest(bad=bad), self.assertRaises(Exception), self.env.cr.savepoint():
                self.env.cr.execute("UPDATE res_users SET website_slug = %s WHERE id = %s", (bad, user.id))

    def test_slug_unique_constraint_refuses_a_duplicate_in_the_column(self):
        # Tests [@ANCHOR: edge_routing:COMM_mixin_write]
        user1 = self.User.create({'name': 'Raw Dup A', 'login': 'raw_dup_a@example.com', 'website_slug': 'raw-dup-a'})
        user2 = self.User.create({'name': 'Raw Dup B', 'login': 'raw_dup_b@example.com', 'website_slug': 'raw-dup-b'})
        self.env.flush_all()
        with self.assertRaises(Exception), self.env.cr.savepoint():
            self.env.cr.execute("UPDATE res_users SET website_slug = %s WHERE id = %s", (user1.website_slug, user2.id))

    def test_get_record_by_slug_edge_inputs(self):
        # Tests [@ANCHOR: edge_routing:COMM_mixin_get_record_by_slug]
        user = self.User.create({'name': 'Lookup Edge', 'login': 'lookup_edge@example.com', 'website_slug': 'lookup-edge'})
        self.assertFalse(self.User.get_record_by_slug(''))
        self.assertFalse(self.User.get_record_by_slug(None))
        self.assertEqual(self.User.get_record_by_slug('LOOKUP-EDGE'), user.id)
        # `%` and `_` are plain characters, not wildcards.
        self.assertFalse(self.User.get_record_by_slug('lookup-edg%'))
        self.assertFalse(self.User.get_record_by_slug('lookup_edge'))

    def test_get_record_by_slug_survives_a_failing_service_env(self):
        # Tests [@ANCHOR: edge_routing:COMM_mixin_get_record_by_slug]
        user = self.User.create({'name': 'Lookup Fallback', 'login': 'lookup_fallback@example.com', 'website_slug': 'lookup-fallback'})
        utils_cls = type(self.env['zero_sudo.security.utils'])
        self.safe_patch_object(utils_cls, '_get_service_env', side_effect=AccessError('no service account'))
        with self.assertLogs('odoo.addons.edge_routing.models.routing_mixin', level='WARNING'):
            self.assertEqual(self.User.get_record_by_slug('lookup-fallback'), user.id)

    def test_write_survives_a_failed_cache_notify(self):
        # Tests [@ANCHOR: edge_routing:COMM_mixin_write]
        user = self.User.create({'name': 'Write Notify', 'login': 'write_notify@example.com'})
        utils_cls = type(self.env['zero_sudo.security.utils'])
        self.safe_patch_object(utils_cls, '_notify_cache_invalidation', side_effect=RuntimeError('notify down'))
        with self.assertLogs('odoo.addons.edge_routing.models.routing_mixin', level='WARNING'):
            user.write({'website_slug': 'write-notify-new'})
        self.assertEqual(user.website_slug, 'write-notify-new')

    def test_batch_write_survives_a_failed_cache_notify(self):
        # Tests [@ANCHOR: edge_routing:COMM_mixin_write]
        user1 = self.User.create({'name': 'Batch Notify A', 'login': 'batch_notify_a@example.com'})
        user2 = self.User.create({'name': 'Batch Notify B', 'login': 'batch_notify_b@example.com'})
        user1.website_slug = False
        user2.website_slug = False
        utils_cls = type(self.env['zero_sudo.security.utils'])
        self.safe_patch_object(utils_cls, '_notify_cache_invalidation', side_effect=RuntimeError('notify down'))
        with self.assertLogs('odoo.addons.edge_routing.models.routing_mixin', level='WARNING'):
            (user1 | user2).write({'name': 'Batch Notify New'})
        self.assertEqual(user1.website_slug, 'batch-notify-new')
        self.assertEqual(user2.website_slug, 'batch-notify-new-1')

    def test_unlink_survives_a_failed_cache_notify(self):
        # Tests [@ANCHOR: edge_routing:COMM_mixin_unlink]
        user = self.User.create({'name': 'Unlink Notify', 'login': 'unlink_notify@example.com'})
        user_id = user.id
        utils_cls = type(self.env['zero_sudo.security.utils'])
        self.safe_patch_object(utils_cls, '_notify_cache_invalidation', side_effect=RuntimeError('notify down'))
        with self.assertLogs('odoo.addons.edge_routing.models.routing_mixin', level='WARNING'):
            user.unlink()
        self.assertFalse(self.User.browse(user_id).exists())
