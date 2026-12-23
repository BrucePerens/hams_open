# -*- coding: utf-8 -*-
# SPDX-License-Identifier: AGPL-3.0-or-later
# Part of Odoo. See LICENSE file for full copyright and licensing details.
#
# This file is part of the HAMS project and is licensed under the AGPL-3.0-or-later license.
# See the LICENSE file in the project root for full license information.
import io
import tarfile
import hashlib
import os
import stat
from unittest.mock import MagicMock
from odoo import tools
from odoo.tests.common import tagged
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase
from odoo.addons.zero_sudo.tests.real_transaction import RealTransactionCase


@tagged("post_install", "-at_install", "integration")
class TestBinaryManifestIntegration(HamsTransactionCase):
    # [@ANCHOR: test_binary_manifest_integration]

    def setUp(self):
        super().setUp()
        self.data_dir = tools.config.get("data_dir", "/var/lib/odoo")
        self.bin_dir = os.path.join(self.data_dir, "hams_bin")
        if not os.path.exists(self.bin_dir):
            os.makedirs(self.bin_dir, exist_ok=True)
            os.chmod(self.bin_dir, 0o750)

        # See test_binary_manifest.py's own setUp for the full explanation:
        # _download_and_extract() now does a real DNS-based SSRF check on
        # the download host before making any request, which this offline
        # test suite shouldn't depend on live DNS to exercise.
        self.safe_patch(
            "odoo.addons.binary_downloader.models.binary_utils.BinaryDownloaderMixin._assert_host_is_ssrf_safe",
            return_value=None,
        )

        self.test_bin = os.path.join(self.bin_dir, "kopia")
        if os.path.exists(self.test_bin):
            os.remove(self.test_bin)

    def test_kopia_install_integration(self):
        # [!] DIAGNOSTIC FOR AI: Physical integration test for kopia installation.
        # Ensure it's not on system PATH to force local install
        self.safe_patch("shutil.which", return_value=None)

        tar_stream = io.BytesIO()
        with tarfile.open(  # audit-ignore-path  # fmt: skip
            fileobj=tar_stream, mode="w:gz"
        ) as tar:  # audit-ignore-path  # fmt: skip
            content = b"dummy kopia content"
            tarinfo = tarfile.TarInfo(name="kopia")
            tarinfo.size = len(content)
            tar.addfile(tarinfo, io.BytesIO(content))

        tar_bytes = tar_stream.getvalue()
        expected_checksum = hashlib.sha256(tar_bytes).hexdigest()

        # Update the manifest record in the database to use our dummy checksum and url
        manifest = self.env.ref("binary_downloader.binary_manifest_kopia")
        manifest.write(
            {"checksum": expected_checksum, "url": "https://dummy.internal/kopia.tar.gz"}
        )

        # Update test_bin to the variant name and clean it
        self.test_bin = os.path.join(
            self.bin_dir,
            manifest._get_target_filename(manifest.name, manifest.checksum),
        )
        if os.path.exists(self.test_bin):
            os.remove(self.test_bin)

        class MockResponse(io.BytesIO):
            def getheader(self, name, default=None):
                return None

        # _download_and_extract() calls urlopen() twice -- once for a
        # HEAD request (`with urlopen(...): pass`, which closes the
        # response on exit) and again for the real GET. A single shared
        # return_value instance would come back already-closed for the
        # second call ("ValueError: I/O operation on closed file"), so
        # hand back a fresh MockResponse each time instead.
        self.safe_patch(
            "odoo.addons.binary_downloader.models.binary_utils._urlopen_ssrf_safe",
            side_effect=lambda *args, **kwargs: MockResponse(tar_bytes),
        )

        path = self.env["binary.manifest"].ensure_executable("kopia")

        self.assertEqual(
            path, self.test_bin, "[!] DIAGNOSTIC FOR AI: path must match test_bin"
        )
        self.assertTrue(os.path.exists(path), "[!] DIAGNOSTIC FOR AI: path must exist")
        self.assertTrue(
            os.access(path, os.X_OK), "[!] DIAGNOSTIC FOR AI: path must be executable"
        )

        # Verify it's actually an executable by checking its mode
        mode = os.stat(path).st_mode
        self.assertTrue(
            bool(mode & stat.S_IXUSR),
            "[!] DIAGNOSTIC FOR AI: mode must have executable bit set",
        )

    def test_pure_python_symlink_engine(self):
        # Tests [@ANCHOR: COMM_pure_python_symlink_engine]

        # Tests [@ANCHOR: binary_tenant_link_compute_symlink_path]
        website = self.env["website"].search([], limit=1)
        if not website:
            website = self.env["website"].create({"name": "Test Tenant"})

        manifest = self.env["binary.manifest"].create(
            {
                "name": "test_symlink_bin",
                "url": "https://odoo-service.internal",
                "checksum": "fake_checksum",
            }
        )
        version = self.env["binary.version"].create(
            {
                "manifest_id": manifest.id,
                "version_number": "1.0",
                "url": "https://odoo-service.internal/1.0",
                "checksum": "fake",
            }
        )

        mock_symlink = self.safe_patch("os.symlink")
        self.safe_patch("os.makedirs")
        self.safe_patch("os.chmod")
        self.safe_patch("os.path.lexists", return_value=False)

        self.safe_patch_object(
            type(version), "action_download_to_pool", return_value=True
        )
        self.safe_patch_object(
            type(version), "_get_central_path", return_value="/fake/central/path"
        )

        link = self.env["binary.tenant.link"].create(
            {
                "website_id": website.id,
                "manifest_id": manifest.id,
                "active_version_id": version.id,
            }
        )

        mock_symlink.assert_called_once_with(
            "/fake/central/path",
            link.symlink_path,
        )

@tagged("post_install", "-at_install", "integration")
class TestBinaryManifestReal(RealTransactionCase):

    def test_pager_integration_batching(self):
        # Tests [@ANCHOR: binary_version_action_notify_tenants]

        # Tests [@ANCHOR: binary_tenant_link_create]
        # [!] DIAGNOSTIC FOR AI: Testing that PagerDuty notification batches iteratively.
        # binary.version and binary.tenant.link only grant CRUD to
        # binary_downloader.group_binary_downloader_manager (and read-only
        # to base.group_portal) -- unlike binary.manifest, there is no
        # base.group_system ACL row, so even the admin test user can't
        # create these directly and this must go through the manager
        # service account, matching how the module is actually used.
        manager_svc = self.env["zero_sudo.security.utils"]._get_service_uid(
            "binary_downloader.user_binary_downloader_service"
        )

        website = self.env["website"].search([], limit=1)
        if not website:
            website = self.env["website"].create({"name": "Test Tenant"})

        mock_urlopen = self.safe_patch("odoo.addons.binary_downloader.models.binary_utils._urlopen_ssrf_safe")
        mock_response = MagicMock()
        mock_response.read.side_effect = [b"data", b""]
        mock_response.__enter__.return_value = mock_response
        mock_urlopen.return_value = mock_response


        manifest = self.env["binary.manifest"].with_user(manager_svc).create({
            "name": "pager_test",
            "url": "https://example.com/pager",
            "checksum": "fake",
        })
        version1 = self.env["binary.version"].with_user(manager_svc).create({
            "manifest_id": manifest.id,
            "version_number": "1.0",
            "url": "https://example.com/1.0",
            "checksum": "fake1",
        })
        version2 = self.env["binary.version"].with_user(manager_svc).create({
            "manifest_id": manifest.id,
            "version_number": "2.0",
            "url": "https://example.com/2.0",
            "checksum": "fake2",
        })
        
        # Create many links for different websites
        new_sites = self.env["website"].create([{"name": f"Test Tenant {i}"} for i in range(15)])
        links = [
            {
                "website_id": site.id,
                "manifest_id": manifest.id,
                "active_version_id": version1.id,
            }
            for site in new_sites
        ]
            
        self.safe_patch_object(type(self.env["binary.version"]), "action_download_to_pool")
        self.env["binary.tenant.link"].with_user(manager_svc).create(links)
        
        original_search = self.env["binary.tenant.link"].__class__.search
        call_limits = []
        
        def mock_search(*args, **kwargs):
            call_limits.append((kwargs.get('offset', 0), kwargs.get('limit', None)))
            return original_search(*args, **kwargs)
            
        self.safe_patch_object(type(self.env["binary.tenant.link"]), "search", mock_search)
        
        mock_incident_create = self.safe_patch_object(type(self.env["pager.incident"]), "create")
        self.safe_patch_object(type(self.env['ir.config_parameter']), 'get_param', return_value='https://test')
        
        version2.action_notify_tenants()
        
        self.assertTrue(len(call_limits) >= 2, "[!] DIAGNOSTIC FOR AI: Search was not called in a batched loop")
        self.assertTrue(any(offset > 0 for offset, limit in call_limits), "[!] DIAGNOSTIC FOR AI: Offset was not incremented")
        self.assertTrue(mock_incident_create.called, "[!] DIAGNOSTIC FOR AI: Pager incidents should be created")



    def test_renaming_a_manifest_moves_its_tenant_symlinks(self):
        # Tests [@ANCHOR: binary_manifest_write]
        manager_svc = self.env["zero_sudo.security.utils"]._get_service_uid(
            "binary_downloader.user_binary_downloader_service"
        )
        manifest = self.env["binary.manifest"].with_user(manager_svc).create(
            {"name": "rename_old", "url": "https://example.com/r", "checksum": "fake"}
        )
        version = self.env["binary.version"].with_user(manager_svc).create(
            {"manifest_id": manifest.id, "version_number": "1.0", "url": "https://example.com/1.0", "checksum": "f1"}
        )
        site = self.env["website"].create({"name": "Rename Tenant"})
        link_model = type(self.env["binary.tenant.link"])
        self.safe_patch_object(type(self.env["binary.version"]), "action_download_to_pool")
        self.safe_patch_object(link_model, "apply_symlink", return_value=True)
        link = self.env["binary.tenant.link"].with_user(manager_svc).create(
            {"website_id": site.id, "manifest_id": manifest.id, "active_version_id": version.id}
        )
        old_path = link.symlink_path
        self.assertTrue(old_path.endswith("rename_old"))
        self.safe_patch("os.path.islink", return_value=True)
        mock_unlink = self.safe_patch("os.unlink")
        link_model.apply_symlink.reset_mock()
        manifest.with_user(manager_svc).write({"name": "rename_new"})
        mock_unlink.assert_called_once_with(old_path)
        link_model.apply_symlink.assert_called_once()
        self.assertTrue(link.symlink_path.endswith("rename_new"))

    def test_notify_tenants_really_creates_the_pager_incident(self):
        # Tests [@ANCHOR: binary_version_action_notify_tenants]
        # test_pager_integration_batching above mocks pager.incident.create, which hid that the binary downloader
        # service account has no create ACL on pager.incident (found by hams_shared check_service_account_acl.py).
        # Nothing is mocked here: the incident must really be created.
        manager_svc = self.env["zero_sudo.security.utils"]._get_service_uid(
            "binary_downloader.user_binary_downloader_service"
        )
        manifest = self.env["binary.manifest"].with_user(manager_svc).create(
            {"name": "pager_real", "url": "https://example.com/pager", "checksum": "fake"}
        )
        old = self.env["binary.version"].with_user(manager_svc).create(
            {"manifest_id": manifest.id, "version_number": "1.0", "url": "https://example.com/1.0", "checksum": "f1"}
        )
        new = self.env["binary.version"].with_user(manager_svc).create(
            {"manifest_id": manifest.id, "version_number": "2.0", "url": "https://example.com/2.0", "checksum": "f2"}
        )
        site = self.env["website"].create({"name": "Notify Real Tenant"})
        self.safe_patch_object(type(self.env["binary.version"]), "action_download_to_pool")
        self.env["binary.tenant.link"].with_user(manager_svc).create(
            {"website_id": site.id, "manifest_id": manifest.id, "active_version_id": old.id}
        )
        new.action_notify_tenants()
        incident = self.env["pager.incident"].search(
            [("source", "=", "binary_update"), ("website_id", "=", site.id)]
        )
        self.assertTrue(incident, "no pager.incident was created for the new binary version")
