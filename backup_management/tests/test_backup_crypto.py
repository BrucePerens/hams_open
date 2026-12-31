# -*- coding: utf-8 -*-
# Copyright © Bruce Perens K6BP. All Rights Reserved.
# This software is released under the AGPL-3.0-or-later License.
import base64
import os
from cryptography.fernet import Fernet
from odoo.exceptions import UserError
from odoo.tests.common import tagged
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase


@tagged("post_install", "-at_install")
class TestBackupCrypto(HamsTransactionCase):
    """
    kopia_password/secret_key are stored encrypted (kopia_password_crypt/
    secret_key_crypt) via a real Fernet key from ODOO_BACKUP_CRYPTO_KEY or
    HAMS_CRYPTO_KEY -- nothing in this module had ever actually round-
    tripped a value through real encrypt/decrypt before this.
    """

    def setUp(self):
        super().setUp()
        self.env.user.write(
            {
                "group_ids": [
                    (4, self.env.ref("backup_management.group_backup_admin").id)
                ]
            }
        )
        self._original_env = os.environ.copy()
        os.environ["ODOO_BACKUP_CRYPTO_KEY"] = Fernet.generate_key().decode(
            "utf-8"
        )

    def tearDown(self):
        os.environ.clear()
        os.environ.update(self._original_env)
        super().tearDown()

    def test_a_standard_base64_host_key_is_usable(self):
        # Tests [@ANCHOR: backup_management:get_fernet]
        os.environ["ODOO_BACKUP_CRYPTO_KEY"] = base64.b64encode(b"\xfb\xff" * 16).decode("ascii")
        fernet = self.env["backup.config"]._get_fernet()
        self.assertEqual(fernet.decrypt(fernet.encrypt(b"v")), b"v")

    def test_kopia_password_round_trips_through_real_encryption(self):
        # Tests [@ANCHOR: backup_management:get_fernet]
        # Tests [@ANCHOR: backup_management:COMM_crypt_field]

        # Tests [@ANCHOR: backup_management:COMM_compute_encrypted_field]

        # Tests [@ANCHOR: backup_management:COMM_inverse_encrypted_field]

        # Tests [@ANCHOR: backup_management:COMM_compute_kopia_password]

        # Tests [@ANCHOR: backup_management:COMM_inverse_kopia_password]
        config = self.env["backup.config"].create(
            {
                "name": "Crypto Test Kopia",
                "engine": "kopia",
                "target_path": "/var/lib/odoo/backups/crypto_test_kopia",
                "kopia_password": "s3cr3t-passphrase",
            }
        )
        self.assertTrue(config.kopia_password_crypt)
        self.assertNotEqual(config.kopia_password_crypt, "s3cr3t-passphrase")
        config.invalidate_recordset(["kopia_password"])
        self.assertEqual(config.kopia_password, "s3cr3t-passphrase")

    def test_secret_key_round_trips_through_real_encryption(self):
        # Tests [@ANCHOR: backup_management:COMM_compute_secret_key]

        # Tests [@ANCHOR: backup_management:COMM_inverse_secret_key]
        config = self.env["backup.config"].create(
            {
                "name": "Crypto Test S3",
                "engine": "kopia",
                "target_path": "/var/lib/odoo/backups/crypto_test_s3",
                "storage_type": "s3",
                "secret_key": "AKIA_FAKE_SECRET_VALUE",
            }
        )
        self.assertTrue(config.secret_key_crypt)
        self.assertNotEqual(config.secret_key_crypt, "AKIA_FAKE_SECRET_VALUE")
        config.invalidate_recordset(["secret_key"])
        self.assertEqual(config.secret_key, "AKIA_FAKE_SECRET_VALUE")

    def test_no_crypto_key_configured_raises_rather_than_silently_discarding(self):
        # Tests [@ANCHOR: backup_management:COMM_crypt_field]

        # Two details of this test matter.
        #
        # First, `del os.environ["ODOO_BACKUP_CRYPTO_KEY"]` doesn't actually
        # achieve "no crypto key configured": `_get_fernet()` falls back to
        # `HAMS_CRYPTO_KEY`, and `HamsTransactionCase.setUpClass()`
        # (zero_sudo/tests/common.py) sets that via `os.environ.setdefault`
        # -- a PROCESS-WIDE mutation that persists for the rest of the same
        # `test.py` invocation once ANY earlier test class has run. By the
        # time this specific test runs in a real combined suite, some
        # earlier test has near-certainly already set `HAMS_CRYPTO_KEY`, so
        # `_get_fernet()` still resolves a real key regardless of this
        # test's own `del`. Patching `_get_fernet` directly simulates "no
        # key resolves" reliably, independent of whatever the rest of the
        # suite has already done to the process environment.
        #
        # Second, and more importantly: this test's own name and assertion
        # described behavior `_crypt_field()` does not have. It deliberately
        # does not "silently return False, discarding the admin's typed
        # plaintext" when no key is configured (see that method's comment);
        # it raises UserError, per this project's fail-fast philosophy -- a
        # credential that looks saved but silently wasn't is a
        # confidentiality/durability risk. This test asserts that current,
        # intentional behavior, rather than the older "silently return False"
        # behavior a stale assertion would expect. It must also be listed in
        # tests/__init__.py, or it never runs at all.
        self.safe_patch_object(
            type(self.env["backup.config"]), "_get_fernet", return_value=None
        )
        with self.assertRaises(UserError):
            self.env["backup.config"].create(
                {
                    "name": "No Key Test",
                    "engine": "kopia",
                    "target_path": "/var/lib/odoo/backups/no_key_test",
                    "kopia_password": "whatever",
                }
            )
