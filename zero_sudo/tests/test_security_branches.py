# -*- coding: utf-8 -*-
# This file is part of hams_open, an open source module.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Branch coverage for zero_sudo decision code the module suite left unexercised: the robots.txt wildcard matcher,
the SSRF fetcher's IP-literal test and the backup key read from the secret store. Test values only."""

from odoo.tests.common import tagged

from odoo.addons.zero_sudo.daemon import robots_txt_policy as policy
from odoo.addons.zero_sudo.daemon import secret_store as ss
from odoo.addons.zero_sudo.daemon import ssrf_safe_fetch as sf
from odoo.addons.zero_sudo.models import module_secrets as ms
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase


class _DictBackend:
    label = "test"

    def __init__(self, values):
        self.values = values

    def get(self, name):
        return self.values.get(ss.check_name(name))


@tagged("post_install", "-at_install")
class TestRobotsPatternBranches(HamsTransactionCase):

    def test_wildcard_pattern_whose_prefix_is_absent_does_not_match(self):
        # Tests [@ANCHOR: zero_sudo:robots_txt_policy_pattern_matches]
        self.assertFalse(policy._pattern_matches("/admin*x", "/public/x"))

    def test_wildcard_pattern_with_a_missing_middle_piece_does_not_match(self):
        # Tests [@ANCHOR: zero_sudo:robots_txt_policy_pattern_matches]
        self.assertFalse(policy._pattern_matches("/a*b*c", "/a-c-only"))
        self.assertTrue(policy._pattern_matches("/a*b*c", "/a-b-c"))

    def test_anchored_tail_may_not_reuse_text_a_middle_piece_consumed(self):
        # Tests [@ANCHOR: zero_sudo:robots_txt_policy_pattern_matches]
        self.assertFalse(policy._pattern_matches("/a*ab*ab$", "/aab"))
        self.assertTrue(policy._pattern_matches("/a*ab$", "/aab"))

    def test_unanchored_wildcard_tail_matches_anywhere_after_the_prefix(self):
        # Tests [@ANCHOR: zero_sudo:robots_txt_policy_pattern_matches]
        self.assertTrue(policy._pattern_matches("/a*z", "/a/b/z/c"))
        self.assertFalse(policy._pattern_matches("/a*z", "/a/b/c"))

    def test_an_overlong_line_is_ignored_rather_than_parsed(self):
        # Tests [@ANCHOR: zero_sudo:robots_txt_policy_groups]
        body = "User-agent: *\nDisallow: /" + "a" * (policy.MAX_LINE_CHARS + 1) + "\nDisallow: /secret\n"
        groups = policy._groups(body)
        self.assertEqual(groups, [(["*"], [("disallow", "/secret")])])


@tagged("post_install", "-at_install")
class TestSsrfIpLiteralBranches(HamsTransactionCase):

    def test_ip_literals_are_recognised_and_hostnames_are_not(self):
        # Tests [@ANCHOR: zero_sudo:ssrf_safe_fetch_is_ip_literal]
        self.assertTrue(sf._is_ip_literal("192.0.2.7"))
        self.assertTrue(sf._is_ip_literal("2001:db8::1"))
        self.assertFalse(sf._is_ip_literal("club.example"))

    def test_an_ip_literal_host_is_never_repaired_through_aia(self):
        # Tests [@ANCHOR: zero_sudo:ssrf_safe_fetch_verified_intermediate]
        self.assertIsNone(sf._verified_intermediate(None, "192.0.2.7", 443, None, "test", 1))


@tagged("post_install", "-at_install")
class TestBackupKeyFromStoreBranches(HamsTransactionCase):

    def setUp(self):
        super().setUp()
        self.store_values = {ms.BACKUP_KEY_NAME: "test-backup-key"}
        self.safe_patch_object(
            ms, "module_secret_store", side_effect=lambda: ss.SecretStore([_DictBackend(self.store_values)]))

    def _group(self, on):
        self.safe_patch_object(ms, "enabled_groups", return_value=frozenset({"backup"}) if on else frozenset())

    def test_group_off_leaves_the_backup_key_to_the_environment(self):
        # Tests [@ANCHOR: zero_sudo:module_secrets_backup_key_from_store]
        self._group(False)
        self.assertIsNone(ms.backup_key_from_store())

    def test_group_on_serves_the_stored_backup_key(self):
        # Tests [@ANCHOR: zero_sudo:module_secrets_backup_key_from_store]
        self._group(True)
        self.assertEqual(ms.backup_key_from_store(), "test-backup-key")

    def test_group_on_with_a_missing_or_empty_entry_is_an_error(self):
        # Tests [@ANCHOR: zero_sudo:module_secrets_backup_key_from_store]
        self._group(True)
        self.store_values[ms.BACKUP_KEY_NAME] = ""
        with self.assertRaises(ss.SecretNotFound):
            ms.backup_key_from_store()
        self.store_values.clear()
        with self.assertRaises(ss.SecretNotFound):
            ms.backup_key_from_store()
