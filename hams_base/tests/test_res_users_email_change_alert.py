# -*- coding: utf-8 -*-
"""
Real coverage for res_users.py's write() override -- had zero test coverage before this file
(confirmed by grepping tests/ for a matching test). It sends a security-alert email to a user's OLD
address whenever their email or login changes; nothing had ever proven that email is actually
created, addressed to the right recipient, or that it survives a no-op write (same email, or an
unrelated field change) without being sent needlessly.
"""
from unittest.mock import MagicMock

from odoo.exceptions import AccessError
from odoo.tests import tagged
from odoo.tools.translate import code_translations
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase


@tagged("post_install", "-at_install")
class TestResUsersEmailChangeAlert(HamsTransactionCase):
    def test_changing_email_creates_a_security_alert_mail_to_the_old_address(self):
        # Tests [@ANCHOR: hams_base:COMM_res_users_write]
        user = self.env["res.users"].create(
            {
                "name": "Email Change Test User",
                "login": "email_change_test@example.com",
                "email": "email_change_test@example.com",
            }
        )
        mails_before = self.env["mail.mail"].search_count([])
        user.write({"email": "new_address@example.com"})
        mails_after = self.env["mail.mail"].search([], order="id desc", limit=1)

        self.assertGreater(
            self.env["mail.mail"].search_count([]),
            mails_before,
            "Changing email must create a new mail.mail record.",
        )
        self.assertEqual(mails_after.email_to, "email_change_test@example.com")
        self.assertIn("new_address@example.com", mails_after.body_html)
        # ham_base counts a message with this header in its own hourly pool, not the shared bulk cap.
        self.assertIn("X-Hams-Security-Mail", mails_after.headers)

    def test_the_alert_is_queued_not_sent_before_the_change_commits(self):
        # Tests [@ANCHOR: hams_base:COMM_res_users_write]
        user = self.env["res.users"].create(
            {"name": "Queued Alert User", "login": "queued_alert@example.com", "email": "queued_alert@example.com"}
        )
        sent_now = []
        self.safe_patch_object(
            type(self.env["mail.mail"]), "send", new=lambda mails, *a, **k: sent_now.extend(mails.ids)
        )
        user.write({"email": "queued_alert_new@example.com"})
        ours = self.env["mail.mail"].browse(sent_now).filtered(lambda m: "HAMS Email Address" in (m.subject or ""))
        self.assertFalse(ours, "a rollback of the change must also drop the alert, so it is queued")
        queued = self.env["mail.mail"].search(
            [("email_to", "=", "queued_alert@example.com"), ("state", "=", "outgoing"),
             ("subject", "ilike", "HAMS Email Address")]
        )
        self.assertTrue(queued)

    def test_an_unrelated_field_write_sends_no_alert(self):
        user = self.env["res.users"].create(
            {
                "name": "No Alert Test User",
                "login": "no_alert_test@example.com",
                "email": "no_alert_test@example.com",
            }
        )
        mails_before = self.env["mail.mail"].search_count([])
        user.write({"name": "Renamed User"})
        self.assertEqual(self.env["mail.mail"].search_count([]), mails_before)

    def test_writing_the_same_email_sends_no_alert(self):
        user = self.env["res.users"].create(
            {
                "name": "Same Email Test User",
                "login": "same_email_test@example.com",
                "email": "same_email_test@example.com",
            }
        )
        mails_before = self.env["mail.mail"].search_count([])
        user.write({"email": "same_email_test@example.com"})
        self.assertEqual(self.env["mail.mail"].search_count([]), mails_before)

    def test_the_alert_is_in_the_members_language(self):
        # Tests [@ANCHOR: hams_base:COMM_res_users_write]
        self.env["res.lang"]._activate_lang("fr_FR")
        user = self.env["res.users"].create(
            {
                "name": "French Alert User",
                "login": "fr_alert_test@example.com",
                "email": "fr_alert_test@example.com",
                "lang": "fr_FR",
            }
        )
        self.safe_patch_object(
            code_translations,
            "python_translations",
            {("hams_base", "fr_FR"): {"Security Alert: Your HAMS Email Address was Changed": "FR alerte"}},
        )
        subjects = []

        def _capture_create(mail_model, vals_list):
            if isinstance(vals_list, dict):
                vals_list = [vals_list]
            subjects.extend(
                vals["subject"]
                for vals in vals_list
                if vals.get("email_to") == "fr_alert_test@example.com"
            )
            return mail_model.browse()

        self.safe_patch_object(type(self.env["mail.mail"]), "create", new=_capture_create)
        user.write({"email": "fr_alert_new@example.com"})
        self.assertIn("FR alerte", subjects, "the alert must be written in the member's language")

    def _user_whose_mail_service_is_broken(self, login):
        user = self.env["res.users"].create({"name": "Broken Mail User", "login": login, "email": login})
        utils = type(self.env["zero_sudo.security.utils"])
        real_get_service_uid = utils._get_service_uid

        # Only the alert's own mail account is broken. Odoo's stock "Security Update" notice, sent by the same write(),
        # looks up other service accounts and must keep working (a blanket failure broke it in the full-system run).
        def _get_service_uid(this, xml_id, *args, **kwargs):
            if xml_id == "zero_sudo.mail_service_internal":
                raise AccessError("simulated: mail service account unusable")
            return real_get_service_uid(this, xml_id, *args, **kwargs)

        self.safe_patch_object(utils, "_get_service_uid", new=_get_service_uid)
        return user

    def test_a_failed_security_alert_opens_a_pager_incident_and_the_change_is_saved(self):
        # Tests [@ANCHOR: hams_base:COMM_security_notice_failure_incident]
        user = self._user_whose_mail_service_is_broken("alert_fail@example.com")
        incidents = MagicMock()
        incidents.env.transaction = MagicMock()
        utils = type(self.env["zero_sudo.security.utils"])
        real_get_service_env = utils._get_service_env

        def _get_service_env(this, xml_id, *args, **kwargs):
            if xml_id == "pager_duty.user_pager_service_internal":
                return {"pager.incident": incidents}
            return real_get_service_env(this, xml_id, *args, **kwargs)

        self.safe_patch_object(utils, "_get_service_env", new=_get_service_env)
        # hams_base alone has no pager_duty, so "pager.incident" is not a model; the code under test checks for it
        # before asking for the service env. Report it as present so the test passes with or without pager_duty.
        env_class = type(self.env)
        real_contains = env_class.__contains__

        def _contains(this, model_name):
            return model_name == "pager.incident" or real_contains(this, model_name)

        self.safe_patch_object(env_class, "__contains__", new=_contains)
        with self.assertLogs("odoo.addons.hams_base.models.res_users", level="ERROR"):
            user.write({"email": "alert_fail_new@example.com"})
        self.assertEqual(user.email, "alert_fail_new@example.com")
        incidents.report_incident.assert_called_once()
        vals = incidents.report_incident.call_args.args[0]
        self.assertIn(str(user.id), vals["description"])
        self.assertNotIn("alert_fail@example.com", vals["description"])

    def test_a_failed_pager_report_for_a_failed_alert_is_logged_not_raised(self):
        # Tests [@ANCHOR: hams_base:COMM_security_notice_failure_incident]
        user = self._user_whose_mail_service_is_broken("alert_fail2@example.com")
        with self.assertLogs("odoo.addons.hams_base.models.res_users", level="ERROR") as logs:
            user.write({"email": "alert_fail2_new@example.com"})
        self.assertEqual(user.email, "alert_fail2_new@example.com")
        self.assertTrue(any("security warning" in line for line in logs.output))
