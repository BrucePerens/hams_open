# -*- coding: utf-8 -*-
# Part of Odoo. See LICENSE file for full copyright and licensing details.
#
# This file is part of hams_open, an open source module.
# License: AGPL-3.0

from odoo.addons.edge_routing.tests.slug_holder import slug_holder
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase
from odoo.exceptions import UserError, ValidationError
from odoo.tests import tagged
from odoo.addons.edge_routing.utils import RESERVED_SLUGS, reserved_slug_words


@tagged("post_install", "-at_install")
class TestCustomDomains(HamsTransactionCase):

    def setUp(self):
        super().setUp()
        self.domain_model = self.env["edge.routing.domain"]
        # cloudflare _inherit's edge.routing.domain and auto-provisions a
        # real Cloudflare custom hostname on create(), requiring a
        # matching website.domain record to exist -- unrelated to what
        # this file tests (domain CRUD/slug resolution), so neutralize it
        # rather than fabricating website fixtures the actual feature
        # under test doesn't need. Guarded so this file still works if
        # cloudflare (not an edge_routing dependency) isn't installed --
        # checked via ir.module.module rather than hasattr() probing the
        # class, since hasattr() is banned for masking architectural type
        # uncertainty (matches ham_base/tests/test_config_parameter_security.py's
        # own established pattern for the identical "optional module
        # installed in this combined test run" situation).
        acl_svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
            "zero_sudo.odoo_facility_service_internal"
        )
        cloudflare_installed = bool(
            self.env["ir.module.module"]
            .with_user(acl_svc_uid)
            .search([("name", "=", "cloudflare"), ("state", "=", "installed")], limit=1)
        )
        if cloudflare_installed:
            domain_cls = type(self.env["edge.routing.domain"])
            self.safe_patch_object(
                domain_cls, "_create_cloudflare_custom_hostname_batch"
            )

    # Tests [@ANCHOR: edge_routing_routing_mixin_edge_routing_mixin]
    # Tests [@ANCHOR: edge_routing_domain_edge_routing_domain]
    def test_01_domain_crud(self):
        # Tests [@ANCHOR: edge_routing:COMM_domain_create]

        # Tests [@ANCHOR: edge_routing:COMM_domain_write]

        # Tests [@ANCHOR: edge_routing:COMM_domain_unlink]

        # Tests [@ANCHOR: edge_routing:COMM_domain_crud_cycle]

        # This does not verify get_target_slug_by_domain() resolution around each CRUD step:
        # that method was deleted because it had no production caller left. Real custom-domain
        # traffic is routed by Odoo core's website.domain, not this table's own lookup.
        domain = self.domain_model.create(
            {"name": "WWW.TESTCLUB.ORG ", "target_slug": slug_holder(self.env, "testclub")}
        )

        self.assertEqual(domain.name, "www.testclub.org")
        self.assertEqual(domain.target_slug, "testclub")

        domain.write({"target_slug": slug_holder(self.env, "newslug")})
        self.assertEqual(domain.target_slug, "newslug")

        domain_id = domain.id
        domain.unlink()
        self.assertFalse(self.domain_model.browse(domain_id).exists())

    def test_02_domain_without_a_dot_is_rejected(self):
        # Tests [@ANCHOR: edge_routing:COMM_domain_check_name]
        """_check_name's FQDN rule (domain.py) had zero test coverage --
        a bare hostname with no dot must be rejected, not silently
        accepted as a routable custom domain."""
        with self.assertRaises(ValidationError):
            self.domain_model.create({"name": "notadomain", "target_slug": "testclub2"})
            self.env.flush_all()

    def test_02b_domain_with_separator_or_junk_is_rejected(self):
        # Tests [@ANCHOR: edge_routing:COMM_domain_check_name]
        """The name is comma-joined into the certbot check target: a comma, slash, space or underscore label is refused."""
        for bad in ("a.com,evil.com", "a.com/x", "a b.com", "-a.com", "a..com", "a.com.", "x" * 64 + ".com"):
            with self.subTest(name=bad), self.assertRaises(ValidationError):
                self.domain_model.create({"name": bad, "target_slug": "testclub2b"})
                self.env.flush_all()

    def test_03_empty_domain_name_is_rejected(self):
        with self.assertRaises(ValidationError):
            self.domain_model.create({"name": "", "target_slug": "testclub3"})
            self.env.flush_all()

    def test_04_reserved_target_slug_is_rejected_on_create(self):
        """_check_name's reserved-slug rule had zero test coverage -- a
        custom domain must not be mappable onto a reserved route (e.g.
        'shack'), which would let it shadow a real, built-in page."""
        with self.assertRaises(ValidationError):
            self.domain_model.create({"name": "www.hijack.org", "target_slug": "shack"})
            self.env.flush_all()

    def test_05_reserved_target_slug_is_rejected_on_write(self):
        domain = self.domain_model.create(
            {"name": "www.testclub4.org", "target_slug": slug_holder(self.env, "testclub4")}
        )
        with self.assertRaises(ValidationError):
            domain.write({"target_slug": "arrl"})
            self.env.flush_all()

    def test_06_reserved_slug_check_is_case_insensitive(self):
        """_check_name lowercases target_slug before comparing against
        RESERVED_SLUGS -- confirm an upper/mixed-case reserved word is
        still caught, not just the exact-case reserved string."""
        with self.assertRaises(ValidationError):
            self.domain_model.create({"name": "www.hijack2.org", "target_slug": "SHACK"})
            self.env.flush_all()

    def test_07_a_live_route_or_language_word_is_rejected_as_target_slug(self):
        # Tests [@ANCHOR: edge_routing:COMM_domain_check_name]
        # Words that are reserved only because a route or a language prefix exists, not in the fixed list.
        live_only = sorted(reserved_slug_words(self.env) - RESERVED_SLUGS)
        self.assertTrue(live_only, "expected live-only reserved words (routes, language prefixes)")
        for word in live_only[:5]:
            with self.assertRaises(ValidationError, msg=word):
                self.domain_model.create({"name": "www.live-word.org", "target_slug": word})
                self.env.flush_all()

    def test_08_a_target_slug_no_site_holds_is_rejected(self):
        # Tests [@ANCHOR: edge_routing:COMM_domain_check_name]
        # Tests [@ANCHOR: edge_routing:test_slug_holder]
        with self.assertRaises(ValidationError):
            self.domain_model.create({"name": "www.nosite.org", "target_slug": "no-site-holds-this"})
            self.env.flush_all()
        domain = self.domain_model.create(
            {"name": "www.hasite.org", "target_slug": slug_holder(self.env, "hasite")}
        )
        with self.assertRaises(ValidationError):
            domain.write({"target_slug": "no-site-holds-this"})
            self.env.flush_all()

    def test_09_a_target_slug_matches_without_regard_to_case(self):
        slug = slug_holder(self.env, "mixedcase")
        domain = self.domain_model.create({"name": "www.mixedcase.org", "target_slug": slug.upper()})
        self.assertFalse(domain.target_missing)

    def test_10_a_slug_freed_after_the_domain_was_saved_is_detected(self):
        # Tests [@ANCHOR: edge_routing:COMM_domain_compute_target_missing]
        # Tests [@ANCHOR: edge_routing:COMM_domain_push_pagerduty]
        slug = slug_holder(self.env, "willfree")
        holder = self.env["res.users"].search([("website_slug", "=", slug)])
        domain = self.domain_model.create({"name": "www.willfree.org", "target_slug": slug})
        self.assertFalse(domain.target_missing)
        holder.write({"website_slug": "renamed-away"})
        domain.invalidate_recordset()
        self.assertTrue(domain.target_missing)
        # The push says so; with no identity configured it then stops (the check runs before the POST).
        self.env["ir.config_parameter"].set_param("pager_duty.domain_api_identity", "")
        with self.assertLogs("odoo.addons.edge_routing.models.domain", "WARNING") as logs, self.assertRaises(UserError):
            self.domain_model.push_all_to_pager_duty()
        self.assertIn("www.willfree.org", "\n".join(logs.output))
