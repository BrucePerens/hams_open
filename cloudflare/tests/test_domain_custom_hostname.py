# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
"""
Real coverage for edge.routing.domain's Cloudflare custom-hostname sync
(models/domain.py) -- had zero test coverage before this file (confirmed
by grepping tests/ for the method names). Every function in that file
(create, unlink, _get_website_mapping,
_create_cloudflare_custom_hostname_batch,
_delete_cloudflare_custom_hostname_batch, action_sync_ssl_status) is
exercised here against a real website whose domain matches the routing
domain's own name, with only the outbound Cloudflare API calls mocked.
"""
from cryptography.fernet import Fernet
from odoo.exceptions import AccessError
from odoo.tests.common import tagged
from odoo.addons.zero_sudo.tests.real_transaction import RealTransactionCase
from odoo.addons.edge_routing.tests.slug_holder import slug_holder


@tagged("post_install", "-at_install")
class TestDomainCustomHostname(RealTransactionCase):
    def setUp(self):
        super().setUp()
        fernet_key = Fernet.generate_key()
        mock_fernet = self.safe_patch(
            "odoo.addons.cloudflare.models.website.WebsiteCloudflare._get_fernet"
        )
        mock_fernet.return_value = Fernet(fernet_key)

        self.slug = slug_holder(self.env, "domain-sync-test")
        self.website = self.env["website"].create(
            {"name": "Domain Sync Test Site", "domain": "domain-sync-test.example"}
        )
        self.website.write(
            {"cloudflare_api_token": "tok", "cloudflare_zone_id": "zone"}
        )

    def test_create_provisions_a_custom_hostname_for_the_matching_website(self):
        # Tests [@ANCHOR: cloudflare:COMM_domain_create]

        # Tests [@ANCHOR: cloudflare:COMM_get_website_mapping]

        # Tests [@ANCHOR: cloudflare:COMM_create_custom_hostname_batch]
        mock_create = self.safe_patch(
            "odoo.addons.cloudflare.models.domain.cf_utils.create_custom_hostname"
        )
        mock_create.return_value = (
            True,
            {"id": "hostname_123", "ssl": {"status": "pending_deployment"}},
        )

        domain = self.env["edge.routing.domain"].create(
            {
                "name": "domain-sync-test.example",
                "target_slug": self.slug,
            }
        )
        mock_create.assert_called_once_with(
            "domain-sync-test.example", "tok", "zone"
        )
        self.assertEqual(domain.cloudflare_hostname_id, "hostname_123")
        self.assertEqual(domain.ssl_status, "pending_deployment")

    def test_create_with_no_matching_website_skips_provisioning_not_raise(self):
        # Tests [@ANCHOR: cloudflare:COMM_create_custom_hostname_batch]

        # See _create_cloudflare_custom_hostname_batch()'s own documented
        # design (that method's comment) -- edge.routing.domain
        # is a generic domain->slug->record mapping used for non-website
        # targets too, so a create() with no matching website is a real,
        # normal case that must succeed (custom-hostname provisioning is
        # just skipped), not something that raises. This test asserts that
        # current, intentional behavior.
        domain = self.env["edge.routing.domain"].create(
            {
                "name": "no-such-website.example",
                "target_slug": self.slug,
            }
        )
        self.assertTrue(domain.exists())
        self.assertFalse(domain.cloudflare_hostname_id)

    def test_unlink_deletes_the_custom_hostname_when_one_exists(self):
        # Tests [@ANCHOR: cloudflare:COMM_domain_unlink]
        # Tests [@ANCHOR: cloudflare:COMM_delete_custom_hostname_batch]
        mock_create = self.safe_patch(
            "odoo.addons.cloudflare.models.domain.cf_utils.create_custom_hostname"
        )
        mock_create.return_value = (True, {"id": "hostname_456", "ssl": {"status": "active"}})
        domain = self.env["edge.routing.domain"].create(
            {
                "name": "domain-sync-test.example",
                "target_slug": self.slug,
            }
        )

        mock_delete = self.safe_patch(
            "odoo.addons.cloudflare.models.domain.cf_utils.delete_custom_hostname"
        )
        mock_delete.return_value = (True, "Custom hostname deleted successfully.")
        domain.unlink()
        mock_delete.assert_called_once_with("hostname_456", "tok", "zone")

    def test_unlink_logs_a_warning_when_the_cloudflare_delete_fails(self):
        # Tests [@ANCHOR: cloudflare:COMM_domain_unlink]
        # Regression for todo 05a5144b: the (bool, str) result of delete_custom_hostname
        # used to be discarded, so a failed delete left an orphaned hostname on Cloudflare
        # with no trace anywhere.
        mock_create = self.safe_patch(
            "odoo.addons.cloudflare.models.domain.cf_utils.create_custom_hostname"
        )
        mock_create.return_value = (True, {"id": "hostname_fail", "ssl": {"status": "active"}})
        domain = self.env["edge.routing.domain"].create(
            {
                "name": "domain-sync-test.example",
                "target_slug": self.slug,
            }
        )
        mock_delete = self.safe_patch(
            "odoo.addons.cloudflare.models.domain.cf_utils.delete_custom_hostname"
        )
        mock_delete.return_value = (False, "API Error")
        with self.assertLogs("odoo.addons.cloudflare.models.domain", level="WARNING") as cm:
            domain.unlink()
        self.assertTrue(
            any("hostname_fail" in line and "API Error" in line for line in cm.output),
            cm.output,
        )

    def test_action_sync_ssl_status_updates_a_changed_status(self):
        # Tests [@ANCHOR: cloudflare:COMM_action_sync_ssl_status]
        mock_create = self.safe_patch(
            "odoo.addons.cloudflare.models.domain.cf_utils.create_custom_hostname"
        )
        mock_create.return_value = (
            True,
            {"id": "hostname_789", "ssl": {"status": "pending_deployment"}},
        )
        domain = self.env["edge.routing.domain"].create(
            {
                "name": "domain-sync-test.example",
                "target_slug": self.slug,
            }
        )
        self.assertEqual(domain.ssl_status, "pending_deployment")

        mock_get = self.safe_patch(
            "odoo.addons.cloudflare.models.domain.cf_utils.get_custom_hostname"
        )
        mock_get.return_value = (True, {"ssl": {"status": "active"}})
        domain.action_sync_ssl_status()
        self.assertEqual(domain.ssl_status, "active")

    def test_unlink_by_a_user_without_the_right_deletes_nothing_at_cloudflare(self):
        # Tests [@ANCHOR: cloudflare:COMM_domain_unlink]
        mock_create = self.safe_patch("odoo.addons.cloudflare.models.domain.cf_utils.create_custom_hostname")
        mock_create.return_value = (True, {"id": "hostname_keep", "ssl": {"status": "active"}})
        domain = self.env["edge.routing.domain"].create(
            {"name": "domain-sync-test.example", "target_slug": self.slug}
        )
        member = self.env["res.users"].create(
            {"name": "Domain Reader", "login": "domain_reader_acl", "group_ids": [(6, 0, [self.env.ref("base.group_user").id])]}
        )
        mock_delete = self.safe_patch("odoo.addons.cloudflare.models.domain.cf_utils.delete_custom_hostname")
        mock_delete.return_value = (True, "deleted")
        with self.assertRaises(AccessError):
            domain.with_user(member).unlink()
        mock_delete.assert_not_called()
        self.assertTrue(domain.exists())
