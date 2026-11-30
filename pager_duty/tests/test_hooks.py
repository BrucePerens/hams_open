# SPDX-License-Identifier: AGPL-3.0-or-later
from odoo.tests import tagged
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase
from odoo.addons.pager_duty import hooks
from odoo.addons.pager_duty.hooks import post_init_hook, _claim_info_alias
import logging
from types import SimpleNamespace

_logger = logging.getLogger(__name__)


@tagged("-at_install", "post_install")
class TestPagerDutyHooks(HamsTransactionCase):

    def setUp(self):
        super().setUp()
        
    def test_post_init_hook_daemon_registration(self):
        # [@ANCHOR: pager_duty:test_post_init_hook_registers_as_own_service_account]
        """post_init_hook registers pager_duty's daemon key as its own service
        account, never as base.user_admin (zero-sudo, least privilege).

        This test used to assert the opposite -- that the hook elevated to
        base.user_admin -- and mocked register_daemon out entirely, so it
        could not show that a narrower identity would even be authorized.
        Now the real register_daemon() runs, including its authorization
        check (a service account may provision a key only for itself); only
        the final key rotation, which writes under /opt/hams/etc/keys, is
        replaced.
        """
        # A host without the hamsd_pager_monitor account registers at the legacy flat file as the service account itself.
        self.safe_patch_object(hooks.grp, "getgrall", return_value=[])
        # A row an earlier run registered under the family directory (this database persists between runs) would keep its group.
        self.env.cr.execute(  # audit-ignore-sql: test fixture, static text
            "DELETE FROM daemon_key_registry WHERE name = 'Pager Duty - Generalized Monitor'"
        )
        registry_cls = type(self.env["daemon.key.registry"])
        original_register = registry_cls.register_daemon
        caller_uids = []

        def spy_register_daemon(registry_self, *args, **kwargs):
            caller_uids.append(registry_self.env.uid)
            return original_register(registry_self, *args, **kwargs)

        self.safe_patch_object(registry_cls, "register_daemon", new=spy_register_daemon)
        rotate = self.safe_patch_object(registry_cls, "_rotate_key_and_write_file")

        post_init_hook(self.env)

        svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
            "pager_duty.user_pager_service_internal"
        )
        self.assertEqual(
            caller_uids,
            [svc_uid],
            "[!] DIAGNOSTIC FOR AI: pager_duty must register its daemon key as its "
            "own service account.",
        )
        self.assertNotIn(self.env.ref("base.user_admin").id, caller_uids)
        self.assertTrue(rotate.called, "register_daemon must reach key rotation.")
        registry = self.env["daemon.key.registry"].search(
            [("name", "=", "Pager Duty - Generalized Monitor")]
        )
        self.assertEqual(registry.user_id.id, svc_uid)

    def test_pager_monitor_key_target(self):
        # [@ANCHOR: pager_duty:test_pager_monitor_key_target]
        # Tests [@ANCHOR: pager_duty:pager_monitor_key_target]
        # Tests [@ANCHOR: pager_duty:register_pager_monitor_key]
        self.safe_patch_object(hooks.grp, "getgrall", return_value=[])
        self.assertEqual(hooks.pager_monitor_key_target(), (hooks.PAGER_MONITOR_LEGACY_KEY_FILE, None))
        self.safe_patch_object(hooks.grp, "getgrall", return_value=[SimpleNamespace(gr_name="hamsd_pager_monitor")])
        self.assertEqual(
            hooks.pager_monitor_key_target(),
            ("/opt/hams/etc/keys/pager_monitor/pager_duty.env", "hamsd_pager_monitor"),
        )
        # With the group, the Daemon Key Manager registers it (only a manager may set an OS group).
        registry_cls = type(self.env["daemon.key.registry"])
        seen = []
        self.safe_patch_object(
            registry_cls, "register_daemon",
            new=lambda registry_self, **kw: seen.append((registry_self.env.uid, kw["env_file_path"], kw["os_group"])),
        )
        hooks.register_pager_monitor_key(self.env)
        manager_uid = self.env["zero_sudo.security.utils"]._get_service_uid("daemon_key_manager.user_daemon_key_manager_service")
        self.assertEqual(seen, [(manager_uid, "/opt/hams/etc/keys/pager_monitor/pager_duty.env", "hamsd_pager_monitor")])

    def test_claims_info_alias_when_free(self):
        # Tests [@ANCHOR: pager_duty_info_alias_claim]
        # info@hams.com routes to hams_helpdesk.ticket, never to a pager
        # incident (pager tickets come only from our monitors). The real module install already
        # ran this hook once; simulate a fresh claim by removing whatever it
        # created first.
        self.env["mail.alias"].search([("alias_name", "=", "info")]).unlink()
        _claim_info_alias(self.env)
        alias = self.env["mail.alias"].search([("alias_name", "=", "info")])
        self.assertEqual(len(alias), 1)
        self.assertEqual(
            alias.alias_model_id,
            self.env.ref("hams_helpdesk.model_hams_helpdesk_ticket"),
        )

    def test_skips_without_crashing_when_info_already_taken(self):
        # Same collision hams_helpdesk used to work around: stock crm's own
        # default Sales Team also claims "info" (crm/data/crm_team_data.xml),
        # and mail.alias.alias_name is globally unique -- a plain <record>
        # data file would hard-crash this module's entire install the moment
        # crm is present. This reproduces that collision directly against
        # the hook that guards against it, without needing crm installed.
        # An UNRELATED owner (not crm's own default Sales Team specifically)
        # must still be left alone -- only that one, documented, Bruce-decided
        # collision gets reclaimed (see the next test).
        self.env["mail.alias"].search([("alias_name", "=", "info")]).unlink()
        other_model = self.env.ref("base.model_res_partner")
        self.env["mail.alias"].create(
            {"alias_name": "info", "alias_model_id": other_model.id}
        )
        _claim_info_alias(self.env)  # must not raise
        aliases = self.env["mail.alias"].search([("alias_name", "=", "info")])
        self.assertEqual(len(aliases), 1)
        self.assertEqual(aliases.alias_model_id, other_model)

    def test_reclaims_info_alias_from_crms_default_sales_team(self):
        # Tests [@ANCHOR: pager_duty_info_alias_claim]
        # Real failure mode on a production host: crm was installed before
        # this hook ever got a chance to run (post_init_hook only fires on a
        # fresh module install), so crm's own default Sales Team claimed
        # "info" first and the old "skip if anything already has it" logic
        # left info@hams.com silently routing to crm.lead -- which broke
        # the SES inbound-mail daemon outright (crm.lead's own message_new()
        # reads a core system parameter the daemon's service account is
        # correctly forbidden from reading). Needs crm actually installed to
        # exercise the real collision this hook now specifically detects.
        sales_team = self.env.ref("sales_team.team_sales_department", raise_if_not_found=False)
        # The team record alone is not proof crm is installed: sales_team ships it without crm, and
        # crm.team only gains `alias_name` (mail.alias.mixin) when crm itself is loaded.
        if not sales_team or "alias_name" not in self.env["crm.team"]._fields:
            self.skipTest(  # burn-ignore-skiptest-soft-dependency: real optional-module gate -- crm is not a pager_duty dependency (auto_install: False), and this test exercises the specific collision that only exists when it's installed, matching _claim_info_alias()'s own graceful degradation when it isn't.
                "crm is not installed in this test database"
            )
        self.env["mail.alias"].search([("alias_name", "=", "info")]).unlink()
        sales_team.write({"alias_name": "info"})
        claim = self.env["mail.alias"].search([("alias_name", "=", "info")])
        # crm.team._alias_get_creation_values() points the alias at crm.lead (the model the mail
        # creates), while the alias's *parent* is the crm.team record that owns it. The hook
        # detects crm's claim by that parent, so that is the premise the setup must reproduce.
        self.assertEqual(
            claim.alias_model_id,
            self.env["ir.model"]._get("crm.lead"),
            "the test setup itself must reproduce crm's real claim before reclaiming it",
        )
        self.assertEqual(claim.alias_parent_model_id, self.env.ref("crm.model_crm_team"))
        self.assertEqual(claim.alias_parent_thread_id, sales_team.id)

        _claim_info_alias(self.env)

        alias = self.env["mail.alias"].search([("alias_name", "=", "info")])
        self.assertEqual(len(alias), 1)
        self.assertEqual(
            alias.alias_model_id,
            self.env.ref("hams_helpdesk.model_hams_helpdesk_ticket"),
            "info@hams.com must route to hams_helpdesk.ticket, not stay with crm's "
            "default Sales Team",
        )
        self.assertFalse(
            sales_team.alias_name,
            "reclaiming must release crm's own alias_name field too, not just "
            "overwrite the shared mail.alias row underneath it",
        )
