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
            ('pager.incident', 'action_escalate_unacknowledged'),
        ):
            with self.subTest(model=model, method=name):
                with self.assertRaises(AccessError):
                    get_public_method(self.env[model], name)


@tagged("post_install", "-at_install")
class TestAutoResolveCallerCheck(HamsTransactionCase):
    """`auto_resolve_incidents` is called over RPC by the pager daemon, so it stays public; it closes incidents, so only a
    service account, the superuser environment or a pager administrator may call it."""

    def _member(self):
        return self.env["res.users"].create({
            "name": "Ordinary Member", "login": "pager_ordinary_member@example.com",
            "group_ids": [(6, 0, [self.env.ref("base.group_user").id])],
        })

    def test_an_ordinary_member_cannot_resolve_incidents(self):
        with self.assertRaises(AccessError):
            self.env["pager.incident"].with_user(self._member()).auto_resolve_incidents("rpc_exposure_source")

    def test_the_pager_service_account_can(self):
        uid = self.env["zero_sudo.security.utils"]._get_service_uid("pager_duty.user_pager_service_internal")
        self.assertTrue(self.env["pager.incident"].with_user(uid).auto_resolve_incidents("rpc_exposure_source"))

    def test_the_superuser_environment_can(self):
        self.assertTrue(self.env.su)
        self.env["pager.incident"].auto_resolve_incidents("rpc_exposure_source")


@tagged("post_install", "-at_install")
class TestFeedStampRead(HamsTransactionCase):
    """The pager monitor reads a feed's stamp through `pager.check.feed_stamp`; its key no longer has a generic get_param."""

    def _daemon_verdict(self, model, method):
        path = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "rpc_exposure.json")
        declared = guard_exposure.Exposure()
        with open(path, encoding="utf-8") as handle:
            declared.merge(json.load(handle), "pager_duty")
        call = policy.Call(model=model, method=method, user_class=policy.USER_SERVICE, login="pager_service_internal",
                           managed=False, orm_standard=False)
        return policy.decide(call, declared)[0]

    def test_the_monitor_key_cannot_call_get_param_but_can_call_feed_stamp(self):
        self.assertEqual(self._daemon_verdict("ir.config_parameter", "get_param"), policy.DENY)
        self.assertEqual(self._daemon_verdict("pager.check", "feed_stamp"), policy.ALLOW)

    def test_the_monitor_key_cannot_call_the_generic_write_but_can_call_report_status(self):
        self.assertEqual(self._daemon_verdict("pager.check", "write"), policy.DENY)
        self.assertEqual(self._daemon_verdict("pager.check", "report_status"), policy.ALLOW)

    def test_report_status_sets_only_status_and_last_run(self):
        # Tests [@ANCHOR: pager_duty:pager_check_report_status]
        # [@ANCHOR: pager_duty:test_report_status_sets_only_status_and_last_run]
        uid = self.env["zero_sudo.security.utils"]._get_service_uid("pager_duty.user_pager_service_internal")
        check = self.env["pager.check"].create({"name": "report_status_check", "check_type": "system", "target": "cpu"})
        before = {name: check[name] for name in ("name", "target", "interval", "check_type")}
        check.with_user(uid).report_status(False)
        self.assertEqual(check.status, "failing")
        self.assertTrue(check.last_run)
        check.with_user(uid).report_status(True)
        self.assertEqual(check.status, "passing")
        self.assertEqual({name: check[name] for name in before}, before)

    def test_an_ordinary_member_cannot_report_a_status(self):
        member = self.env["res.users"].create({
            "name": "Ordinary Member", "login": "pager_status_member@example.com",
            "group_ids": [(6, 0, [self.env.ref("base.group_user").id])],
        })
        check = self.env["pager.check"].create({"name": "report_status_denied", "check_type": "system", "target": "cpu"})
        with self.assertRaises(AccessError):
            check.with_user(member).report_status(False)

    def test_feed_stamp_reads_only_ham_feed_parameters(self):
        # Tests [@ANCHOR: pager_duty:pager_check_feed_stamp]
        # [@ANCHOR: pager_duty:test_feed_stamp_reads_only_ham_feed_parameters]
        self.env["ir.config_parameter"].set_param("ham_feed.noaa", '{"v": 1}')
        self.env["ir.config_parameter"].set_param("ham_feed_private", "not a feed")
        uid = self.env["zero_sudo.security.utils"]._get_service_uid("pager_duty.user_pager_service_internal")
        checks = self.env["pager.check"].with_user(uid)
        self.assertEqual(checks.feed_stamp("noaa"), '{"v": 1}')
        self.assertFalse(checks.feed_stamp("never_reported"))
        self.assertFalse(checks.feed_stamp("database.secret"))  # reads ham_feed.database.secret, never database.secret
        for name in ("../database.secret", "noaa/../x", "UPPER", "", None, "_private", "a" * 65):
            with self.subTest(name=name), self.assertRaises(ValidationError):
                checks.feed_stamp(name)

    def test_an_ordinary_member_cannot_read_a_feed_stamp(self):
        member = self.env["res.users"].create({
            "name": "Ordinary Member", "login": "pager_feed_member@example.com",
            "group_ids": [(6, 0, [self.env.ref("base.group_user").id])],
        })
        with self.assertRaises(AccessError):
            self.env["pager.check"].with_user(member).feed_stamp("noaa")
