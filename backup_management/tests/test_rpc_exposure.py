# SPDX-License-Identifier: AGPL-3.0-or-later

"""`/web/dataset/call_kw` reaches every public method. These methods act through a service account (or return what it reads), and
only Python and cron call them, so they are `@api.private`: an RPC call is refused whatever the caller's groups."""
import json
import os

from odoo.exceptions import AccessError, ValidationError
from odoo.service.model import get_public_method
from odoo.tests.common import tagged

from odoo.addons.hams_rpc_guard import exposure as guard_exposure, policy
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase


@tagged("post_install", "-at_install")
class TestRpcRefusesServiceOnlyMethods(HamsTransactionCase):
    def test_service_only_methods_cannot_be_called_over_rpc(self):
        for model, name in (
            ('backup.config', 'cron_sync_all_backups'),
            ('backup.config', 'cron_trigger_scheduled_backups'),
        ):
            with self.subTest(model=model, method=name):
                with self.assertRaises(AccessError):
                    get_public_method(self.env[model], name)


@tagged("post_install", "-at_install")
class TestWorkerDaemonRights(HamsTransactionCase):
    """The worker daemon's key may set a job's state and a drill time, and nothing wider (it used to hold a generic write)."""

    def setUp(self):
        super().setUp()
        self.config = self.env["backup.config"].create(
            {"name": "Narrow Test", "engine": "kopia", "target_path": "/var/lib/odoo/backups/narrow_test"})
        self.job = self.env["backup.job"].create({"config_id": self.config.id, "job_type": "kopia", "state": "pending"})
        path = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "rpc_exposure.json")
        with open(path, encoding="utf-8") as handle:
            self.declared = guard_exposure.Exposure()
            self.declared.merge(json.load(handle), "backup_management")

    def _verdict(self, model, method):
        call = policy.Call(model=model, method=method, user_class=policy.USER_SERVICE, login="backup_service_internal",
                           managed=True)
        return policy.decide(call, self.declared)[0]

    def test_the_daemon_key_cannot_use_the_generic_write_but_can_use_the_narrow_methods(self):
        # Tests [@ANCHOR: backup_management:job_report_state]
        # Tests [@ANCHOR: backup_management:config_record_drill_time]
        for model, method in (("backup.job", "write"), ("backup.config", "write"), ("backup.config", "unlink"),
                              ("backup.job", "create")):
            with self.subTest(model=model, method=method):
                self.assertEqual(self._verdict(model, method), policy.DENY)
        for model, method in (("backup.job", "report_state"), ("backup.job", "append_log"),
                              ("backup.config", "record_drill_time"), ("backup.config", "report_backup_failure")):
            with self.subTest(model=model, method=method):
                self.assertEqual(self._verdict(model, method), policy.ALLOW)

    def test_job_report_state_sets_only_state_and_log(self):
        # [@ANCHOR: backup_management:test_job_report_state_sets_only_state_and_log]
        self.job.report_state("processing", output_log="Starting kopia backup...\n")
        self.assertEqual((self.job.state, self.job.output_log), ("processing", "Starting kopia backup...\n"))
        self.job.report_state("done")
        self.assertEqual((self.job.state, self.job.output_log), ("done", "Starting kopia backup...\n"))
        with self.assertRaises(ValidationError):
            self.job.report_state("pending")
        self.assertEqual(self.job.state, "done")

    def test_record_drill_time_sets_only_the_drill_time(self):
        # [@ANCHOR: backup_management:test_record_drill_time_sets_only_the_drill_time]
        before = (self.config.name, self.config.target_path, self.config.restore_drill_script)
        self.assertFalse(self.config.last_drill_time)
        self.config.record_drill_time()
        self.assertTrue(self.config.last_drill_time)
        self.assertEqual((self.config.name, self.config.target_path, self.config.restore_drill_script), before)
