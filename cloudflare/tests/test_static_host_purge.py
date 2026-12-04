# Copyright © HAMS project. AGPL-3.0-or-later.
import os

from cryptography.fernet import Fernet
from odoo.tests.common import tagged
from odoo.addons.zero_sudo.tests.real_transaction import RealTransactionCase
from odoo.addons.cloudflare.tests.website_credentials import restore_credentials_after_test


@tagged("post_install", "-at_install")
class TestStaticHostPurge(RealTransactionCase):
    """A changed static file purges the website's CDN host (static.hams.com), whole, because module static files keep their URL."""

    def setUp(self):
        super().setUp()
        self.PurgeQueue = self.env["cloudflare.purge.queue"]
        self.website = self.env["website"].get_current_website()
        restore_credentials_after_test(self, self.website)
        os.environ.setdefault("HAMS_CRYPTO_KEY", Fernet.generate_key().decode("utf-8"))
        self.website.write({"cloudflare_api_token": "tok", "cloudflare_zone_id": "zone"})
        self.safe_patch(
            "odoo.addons.cloudflare.models.website.WebsiteCloudflare._get_cloudflare_credentials",
            return_value=("tok", "zone"),
        )
        self.safe_patch("odoo.addons.caching.models.caching_mixin.CachingMixin.get_fs_stats", return_value=(99999999.0, []))
        self.env["zero_sudo.security.utils"]._set_system_param("cloudflare.last_static_mtime", "0")
        self.PurgeQueue.search([], limit=10000).unlink()

    def _hosts(self):
        return self.PurgeQueue.search([("purge_type", "=", "host")])

    # [@ANCHOR: cloudflare:test_static_host_purge_rows]
    def test_a_changed_static_file_queues_a_purge_of_the_cdn_host_and_the_queue_sends_it(self):
        self.website.write({"cdn_activated": True, "cdn_url": "https://static.example.test"})
        self.env["cloudflare.config.manager"]._trigger_edge_purge_static_assets()
        rows = self._hosts()
        self.assertEqual(rows.mapped("target_item"), ["static.example.test"])
        self.assertEqual(rows.website_id, self.website)
        purge_hosts = self.safe_patch("odoo.addons.cloudflare.models.purge_queue.purge_hosts", return_value=True)
        self.safe_patch("odoo.addons.cloudflare.models.purge_queue.purge_tags", return_value=True)
        self.safe_patch("odoo.addons.cloudflare.models.purge_queue.purge_urls", return_value=True)
        self.safe_patch("odoo.addons.cloudflare.models.purge_queue.purge_everything", return_value=True)
        self.PurgeQueue.process_queue()
        purge_hosts.assert_called_once_with(["static.example.test"], "tok", "zone")
        self.assertFalse(self._hosts())

    def test_a_failed_host_purge_stays_in_the_queue_for_the_hourly_retry(self):
        self.website.write({"cdn_activated": True, "cdn_url": "https://static.example.test"})
        self.env["cloudflare.config.manager"]._trigger_edge_purge_static_assets()
        self.safe_patch("odoo.addons.cloudflare.models.purge_queue.purge_hosts", return_value=False)
        self.safe_patch("odoo.addons.cloudflare.models.purge_queue.purge_tags", return_value=True)
        self.safe_patch("odoo.addons.cloudflare.models.purge_queue.zone_is_gone", return_value=False)
        self.PurgeQueue.process_queue()
        self.assertEqual(self._hosts().mapped("state"), ["failed"])

    def test_a_website_without_a_cdn_gets_no_host_purge(self):
        self.website.write({"cdn_activated": False, "cdn_url": "https://static.example.test"})
        self.env["cloudflare.config.manager"]._trigger_edge_purge_static_assets()
        self.assertFalse(self._hosts())
        self.assertTrue(self.PurgeQueue.search_count([("purge_type", "=", "tag")]))

    def test_nothing_is_queued_while_no_static_file_is_newer(self):
        self.website.write({"cdn_activated": True, "cdn_url": "https://static.example.test"})
        self.env["zero_sudo.security.utils"]._set_system_param("cloudflare.last_static_mtime", "99999999")
        self.env["cloudflare.config.manager"]._trigger_edge_purge_static_assets()
        self.assertFalse(self.PurgeQueue.search([]))

    def test_a_second_run_with_no_file_change_queues_nothing_even_after_a_cached_read(self):
        # Tests [@ANCHOR: cloudflare:COMM_trigger_edge_purge_static_assets]
        """The cron read a cached "0" for the stored mtime and purged on every run; the second run must see the value the first stored."""
        self.website.write({"cdn_activated": True, "cdn_url": "https://static.example.test"})
        utils = self.env["zero_sudo.security.utils"]
        self.assertEqual(utils._get_system_param("cloudflare.last_static_mtime", "0"), "0")  # primes the cached reader with "0"
        manager = self.env["cloudflare.config.manager"]
        manager._trigger_edge_purge_static_assets()
        self.assertTrue(self._hosts())
        self.PurgeQueue.search([], limit=10000).unlink()
        manager._trigger_edge_purge_static_assets()
        self.assertFalse(self.PurgeQueue.search([]))

    def test_a_failure_while_queuing_leaves_the_change_unrecorded_so_the_next_run_retries(self):
        # Tests [@ANCHOR: cloudflare:COMM_trigger_edge_purge_static_assets]
        """The change used to be recorded before the rows were created: a failed create lost the purge for good."""
        self.website.write({"cdn_activated": True, "cdn_url": "https://static.example.test"})
        create = self.safe_patch("odoo.addons.cloudflare.models.purge_queue.CloudflarePurgeQueue.create", side_effect=RuntimeError("db"))
        self.env["cloudflare.config.manager"]._trigger_edge_purge_static_assets()
        create.assert_called()
        utils = self.env["zero_sudo.security.utils"]
        self.assertEqual(utils._get_system_param("cloudflare.last_static_mtime"), "0")

    def test_a_rolled_back_or_deleted_static_file_purges_too(self):
        # Tests [@ANCHOR: cloudflare:COMM_trigger_edge_purge_static_assets]
        """The newest mtime going DOWN (older files restored by a rollback, the newest file deleted) changes what the edge must serve."""
        self.website.write({"cdn_activated": True, "cdn_url": "https://static.example.test"})
        self.env["zero_sudo.security.utils"]._set_system_param("cloudflare.last_static_mtime", "199999999")
        self.env["cloudflare.config.manager"]._trigger_edge_purge_static_assets()
        self.assertEqual(self._hosts().mapped("target_item"), ["static.example.test"])
        self.assertEqual(self.env["zero_sudo.security.utils"]._get_system_param("cloudflare.last_static_mtime"), "99999999")

    def test_a_cron_runs_the_check_as_the_purge_account(self):
        cron = self.env.ref("cloudflare.ir_cron_purge_static_on_change")
        # The cron's model is the purge queue (the purge account may write it; Odoo refuses a cron whose account cannot write its model).
        self.assertEqual(cron.code, 'env["cloudflare.config.manager"]._trigger_edge_purge_static_assets()')
        self.assertEqual(cron.model_id.model, "cloudflare.purge.queue")
        self.assertEqual(cron.user_id, self.env.ref("cloudflare.user_cloudflare_purge"))
