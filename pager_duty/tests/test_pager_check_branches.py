# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
"""pager.check branches no other test reached: provisioning refusals, JSON import errors, the daemon config export."""
import json
import os
import tempfile

from odoo.exceptions import UserError
from odoo.tests.common import tagged
from odoo.tools import mute_logger

from odoo.addons.zero_sudo.tests.common import HamsTransactionCase

CHECK = "odoo.addons.pager_duty.models.pager_check"


@tagged("post_install", "-at_install")
class TestPagerCheckBranches(HamsTransactionCase):
    def setUp(self):
        super().setUp()
        self.admin = self.env.ref("base.user_admin")
        self.Check = self.env["pager.check"].with_user(self.admin)

    def test_provisioning_reports_a_missing_binary_downloader(self):
        # Tests [@ANCHOR: rpc_ensure_executable_security]
        utils = self.env["zero_sudo.security.utils"]
        self.safe_patch_object(type(utils), "_resolve_dependency_cycle", return_value=False)
        res = self.Check.rpc_ensure_executable("ping")
        self.assertEqual(res["status"], "error")
        self.assertIn("not installed", res["message"])

    def test_provisioning_hides_an_unexpected_failure(self):
        # Tests [@ANCHOR: rpc_ensure_executable_security]
        utils = self.env["zero_sudo.security.utils"]
        self.safe_patch_object(type(utils), "_resolve_dependency_cycle", return_value=True)
        self.safe_patch_object(type(utils), "_get_service_uid", side_effect=KeyError("service"))
        with mute_logger(CHECK):
            res = self.Check.rpc_ensure_executable("ping")
        self.assertEqual(res["status"], "error")
        self.assertIn("Internal server error", res["message"])

    def test_pull_refuses_a_missing_config_file(self):
        # Tests [@ANCHOR: pager_duty:action_pull_from_json]
        self.safe_patch_object(type(self.Check), "_get_config_path", return_value="/nonexistent/pager_config.json")
        with self.assertRaisesRegex(UserError, "No JSON configuration"):
            self.Check.action_pull_from_json()

    def test_pull_refuses_invalid_json_and_keeps_the_existing_checks(self):
        # Tests [@ANCHOR: pager_duty:action_pull_from_json]
        keep = self.Check.create({"name": "keep me", "check_type": "system"})
        with tempfile.NamedTemporaryFile("w", suffix=".json") as handle:
            handle.write("{not json")
            handle.flush()
            self.safe_patch_object(type(self.Check), "_get_config_path", return_value=handle.name)
            with mute_logger(CHECK), self.assertRaisesRegex(UserError, "Invalid JSON"):
                self.Check.action_pull_from_json()
        self.assertTrue(keep.exists())

    def test_pull_refuses_an_unreadable_file(self):
        # Tests [@ANCHOR: pager_duty:action_pull_from_json]
        with tempfile.NamedTemporaryFile("w", suffix=".json") as handle:
            self.safe_patch_object(type(self.Check), "_get_config_path", return_value=handle.name)
            self.safe_patch("builtins.open", side_effect=PermissionError("denied"))
            with mute_logger(CHECK), self.assertRaisesRegex(UserError, "Failed to read"):
                self.Check.action_pull_from_json()

    def test_config_path_prefers_the_writable_system_directory(self):
        # Tests [@ANCHOR: generalized_pager_config_path]
        utils = self.env["zero_sudo.security.utils"]
        self.safe_patch_object(type(utils), "_get_service_uid", return_value=self.admin.id)
        with tempfile.TemporaryDirectory() as directory:
            self.safe_patch_object(type(utils), "_get_system_param", return_value=directory)
            self.assertEqual(self.Check._get_config_path(), os.path.join(directory, "pager_config.json"))
        self.safe_patch_object(type(utils), "_get_system_param", return_value="/nonexistent/etc")
        fallback = self.Check._get_config_path()
        self.assertTrue(fallback.endswith(os.path.join("pager_duty", "daemon", "pager_config.json")))

    def test_push_exports_every_optional_field_that_is_set(self):
        # Tests [@ANCHOR: generalized_pager_config]
        parent = self.Check.create({"name": "parent", "check_type": "system"})
        self.Check.create(
            {
                "name": "full",
                "check_type": "system",
                "target": "t",
                "port": 8080,
                "payload_send": "ping",
                "payload_send_hex": "00ff",
                "payload_expect": "pong",
                "dbname": "db",
                "dbuser": "u",
                "query": "SELECT 1",
                "script": "s.sh",
                "rpc_method": "m",
                "rpc_params": "[]",
                "regex": "ok",
                "critical_threshold": 90,
                "warning_threshold": 80,
                "snmp_oid": "1.3.6",
                "partition": "/data",
                "ignored_services": "x.service",
                "grace_period": 30,
                "max_age_seconds": 600,
                "failure_threshold": 3,
                "parent_check_id": parent.id,
                "auto_remediate_script": "fix.sh",
                "comment": "c",
                "executable_path": "/bin/true",
                "executable_args": "-x",
                "sandbox_downloads": "f.bin",
            }
        )
        with tempfile.TemporaryDirectory() as directory:
            path = os.path.join(directory, "pager_config.json")
            self.safe_patch_object(type(self.Check), "_get_config_path", return_value=path)
            res = self.Check.action_push_to_json()
            with open(path, encoding="utf-8") as exported:
                data = json.load(exported)
        self.assertEqual(res["params"]["type"], "success")
        entry = next(c for c in data["checks"] if c["name"] == "full")
        expected = {
            "port": 8080, "send": "ping", "send_hex": "00ff", "expect": "pong", "dbname": "db", "user": "u",
            "query": "SELECT 1", "script": "s.sh", "rpc_method": "m", "rpc_params": "[]", "regex": "ok",
            "critical": 90, "warning": 80, "snmp_oid": "1.3.6", "partition": "/data", "ignored_services": "x.service",
            "grace": 30, "max_age": 600, "threshold": 3, "parent": "parent", "parent_id": parent.id,
            "remediate": "fix.sh", "comment": "c", "executable_path": "/bin/true", "executable_args": "-x",
            "sandbox_downloads": "f.bin",
        }
        for key, value in expected.items():
            self.assertEqual(entry.get(key), value, key)

    def test_push_reports_a_write_failure_instead_of_success(self):
        # Tests [@ANCHOR: generalized_pager_config]
        self.safe_patch_object(type(self.Check), "_get_config_path", return_value="/proc/nope/pager_config.json")
        with mute_logger(CHECK):
            res = self.Check.action_push_to_json()
        self.assertEqual(res["params"]["type"], "danger")
        self.assertTrue(res["params"]["sticky"])
