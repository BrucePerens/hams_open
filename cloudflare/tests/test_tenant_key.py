# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
import base64
from unittest.mock import patch

from cryptography.fernet import Fernet, InvalidToken
from psycopg2 import IntegrityError

from odoo.exceptions import ConcurrencyError, UserError
from odoo.tests.common import tagged
from odoo.tools import mute_logger
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase


@tagged("post_install", "-at_install")
class TestCloudflareTenantKey(HamsTransactionCase):
    """
    Tests [@ANCHOR: cloudflare:COMM_tenant_key_get_or_create_fernet]

    Cloudflare ships to the open source community, where a single install
    commonly serves several unrelated companies (multi-company Odoo is a
    normal deployment shape). These pin the per-company key isolation
    _get_fernet() relies on: two companies must never share a working key,
    and the per-company key must be stable across repeated reads rather
    than regenerated (which would make previously-encrypted values
    permanently undecryptable).
    """

    def setUp(self):
        super().setUp()
        self.company_a = self.env["res.company"].create({"name": "Tenant A"})
        self.company_b = self.env["res.company"].create({"name": "Tenant B"})

    def test_a_standard_base64_host_key_is_usable(self):
        # Tests [@ANCHOR: cloudflare:COMM_tenant_key_get_or_create_fernet]
        key = base64.b64encode(b"\xfb\xff" * 16).decode("ascii")
        utils = type(self.env["zero_sudo.security.utils"])
        with patch.object(utils, "_get_crypto_secret", lambda _self: key):
            self.assertIsNotNone(self.env["cloudflare.tenant.key"]._get_or_create_fernet(self.company_a))
            self.assertEqual(self.env["cloudflare.tenant.key"]._fernet_failure(self.company_a), "unwrap")

    # Tests [@ANCHOR: cloudflare_tenant_key_cloudflare_tenant_key]
    def test_two_companies_get_independent_keys(self):
        # Tests [@ANCHOR: cloudflare:COMM_tenant_key_fields]
        fernet_a = self.env["cloudflare.tenant.key"]._get_or_create_fernet(
            self.company_a
        )
        fernet_b = self.env["cloudflare.tenant.key"]._get_or_create_fernet(
            self.company_b
        )
        self.assertIsNotNone(fernet_a)
        self.assertIsNotNone(fernet_b)

        token_a = self.env["cloudflare.tenant.key"].search(
            [("company_id", "=", self.company_a.id)]
        )
        token_b = self.env["cloudflare.tenant.key"].search(
            [("company_id", "=", self.company_b.id)]
        )
        self.assertEqual(len(token_a), 1)
        self.assertEqual(len(token_b), 1)
        self.assertNotEqual(
            token_a.wrapped_key,
            token_b.wrapped_key,
            "Two different companies must never be issued the same "
            "wrapped per-tenant key.",
        )

        ciphertext = fernet_a.encrypt(b"tenant-a-secret")
        self.assertEqual(fernet_a.decrypt(ciphertext), b"tenant-a-secret")
        with self.assertRaises(InvalidToken):
            fernet_b.decrypt(ciphertext)

    def test_key_is_stable_across_repeated_calls(self):
        first = self.env["cloudflare.tenant.key"]._get_or_create_fernet(
            self.company_a
        )
        second = self.env["cloudflare.tenant.key"]._get_or_create_fernet(
            self.company_a
        )
        self.assertEqual(
            self.env["cloudflare.tenant.key"].search_count(
                [("company_id", "=", self.company_a.id)]
            ),
            1,
            "A second call for the same company must reuse the existing "
            "key, not generate and store a new one.",
        )
        ciphertext = first.encrypt(b"round-trips-across-calls")
        self.assertEqual(second.decrypt(ciphertext), b"round-trips-across-calls")

    def test_website_encryption_is_isolated_per_company(self):
        website_a = self.env["website"].create(
            {"name": "Site A", "company_id": self.company_a.id}
        )
        website_b = self.env["website"].create(
            {"name": "Site B", "company_id": self.company_b.id}
        )
        website_a.write({"cloudflare_turnstile_secret": "shared-plaintext-value"})
        website_b.write({"cloudflare_turnstile_secret": "shared-plaintext-value"})
        website_a.invalidate_recordset(
            ["cloudflare_turnstile_secret", "cloudflare_turnstile_secret_crypt"]
        )
        website_b.invalidate_recordset(
            ["cloudflare_turnstile_secret", "cloudflare_turnstile_secret_crypt"]
        )

        self.assertEqual(website_a.cloudflare_turnstile_secret, "shared-plaintext-value")
        self.assertEqual(website_b.cloudflare_turnstile_secret, "shared-plaintext-value")
        self.assertNotEqual(
            website_a.cloudflare_turnstile_secret_crypt,
            website_b.cloudflare_turnstile_secret_crypt,
            "The same plaintext for two different companies' websites "
            "must not produce ciphertext decryptable with the other "
            "company's key -- confirmed indirectly here since each "
            "round-trips correctly only under its own company's key.",
        )

        fernet_b = self.env["cloudflare.tenant.key"]._get_or_create_fernet(
            self.company_b
        )
        with self.assertRaises(InvalidToken):
            fernet_b.decrypt(website_a.cloudflare_turnstile_secret_crypt.encode("utf-8"))

    def test_get_or_create_fernet_returns_none_without_a_deployment_secret(self):
        mock_secret = self.safe_patch(
            "odoo.addons.zero_sudo.models.security_utils.ZeroSudoSecurityUtils"
            "._get_crypto_secret"
        )
        mock_secret.return_value = ""
        self.assertIsNone(
            self.env["cloudflare.tenant.key"]._get_or_create_fernet(self.company_a)
        )

    def _store_error(self, secret):
        # Tests [@ANCHOR: cloudflare:COMM_crypt_field]
        mock_secret = self.safe_patch(
            "odoo.addons.zero_sudo.models.security_utils.ZeroSudoSecurityUtils"
            "._get_crypto_secret"
        )
        mock_secret.return_value = secret
        website = self.env["website"].create({"name": "Site Err", "company_id": self.company_a.id})
        with mute_logger("odoo.addons.cloudflare.models.tenant_key"), self.assertRaises(UserError) as cm:
            website._crypt_field("x")
        return str(cm.exception)

    def test_missing_key_error(self):
        # Tests [@ANCHOR: cloudflare:COMM_tenant_key_fernet_failure]
        msg = self._store_error("")
        self.assertIn("no deployment-wide", msg)

    def test_malformed_key_error(self):
        # Tests [@ANCHOR: cloudflare:COMM_tenant_key_fernet_failure]
        msg = self._store_error("not-a-fernet-key")
        self.assertIn("malformed", msg)
        self.assertNotIn("no deployment-wide", msg)
        self.assertNotIn("not-a-fernet-key", msg)

    def test_unwrap_failed_error(self):
        # Tests [@ANCHOR: cloudflare:COMM_tenant_key_fernet_failure]
        self.env["cloudflare.tenant.key"].create({
            "company_id": self.company_a.id,
            "wrapped_key": Fernet(Fernet.generate_key()).encrypt(b"x").decode(),
        })
        other = Fernet.generate_key().decode()
        msg = self._store_error(other)
        self.assertIn("cannot be unwrapped", msg)
        self.assertNotIn("malformed", msg)
        self.assertNotIn(other, msg)

    def test_a_company_can_hold_only_one_wrapped_key(self):
        # Tests [@ANCHOR: cloudflare:COMM_tenant_key_compute_name]
        # Tests [@ANCHOR: cloudflare:COMM_tenant_key_fields]
        TenantKey = self.env["cloudflare.tenant.key"]
        TenantKey._get_or_create_fernet(self.company_a)
        existing = TenantKey.search([("company_id", "=", self.company_a.id)])
        self.assertEqual(len(existing), 1)
        self.assertTrue(existing.wrapped_key)
        self.assertIn("Tenant A", existing.name)
        with self.assertRaises(IntegrityError), mute_logger("odoo.sql_db"), self.env.cr.savepoint():
            TenantKey.create({"company_id": self.company_a.id, "wrapped_key": "another"})

    def test_a_simultaneous_first_read_reruns(self):
        # Tests [@ANCHOR: cloudflare:COMM_tenant_key_get_or_create_fernet]
        # Odoo's REPEATABLE READ snapshot cannot see the winner's row, so the loser must ask Odoo to run the
        # request again, not search again and fail with the raw IntegrityError. The race is made deterministic:
        # the row exists, and the first search is blind to it.
        TenantKey = self.env["cloudflare.tenant.key"]
        TenantKey._get_or_create_fernet(self.company_a)
        real_search = type(TenantKey).search
        blind = []

        def blind_first_search(records, *args, **kwargs):
            if not blind:
                blind.append(1)
                return records.browse()
            return real_search(records, *args, **kwargs)

        self.safe_patch_object(type(TenantKey), "search", blind_first_search)
        with mute_logger("odoo.sql_db"), self.assertRaises(ConcurrencyError):
            TenantKey._get_or_create_fernet(self.company_a)
