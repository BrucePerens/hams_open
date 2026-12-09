from odoo import api, models
from odoo.addons.hams_base.log_mask import mask_email
# -*- coding: utf-8 -*-
# from odoo import models, api, _
import html
import logging

_logger = logging.getLogger(__name__)

# [@ANCHOR: hams_base_res_users_res_users]
class ResUsers(models.Model):
    _inherit = "res.users"

    # [@ANCHOR: hams_base:res_users_normalize_login]
    @staticmethod
    def _normalize_login(login):
        """Logins are stored stripped and lowercase (the sign-up form already does this)."""
        return login.strip().lower() if isinstance(login, str) else login

    # [@ANCHOR: hams_base:login_case_insensitive]
    @api.model
    def _get_login_domain(self, login):
        """Match the sign-in box case-insensitively.

        Core compares ``login`` with an exact ``=``, but ``reset_password`` falls back to a
        case-insensitive e-mail match. A member who typed ``N2YCH@icloud.com`` (phone keyboards
        capitalise a callsign-shaped address) therefore got a working reset e-mail and then a
        sign-in that still failed. Normalising here and delegating to super keeps every other
        override in the chain (for example website scoping) and the btree index on ``login``.
        """
        return super()._get_login_domain(self._normalize_login(login))

    # [@ANCHOR: hams_base:res_users_create]
    @api.model_create_multi
    def create(self, vals_list):
        for vals in vals_list:
            if "login" in vals:
                vals["login"] = self._normalize_login(vals["login"])
        return super().create(vals_list)

    # [@ANCHOR: hams_base:COMM_security_notice_failure_incident]
    @api.model
    def _report_security_notice_failure(self, user, masked_old_email):
        """Open a pager incident saying the email-change warning to a member's old address was not sent.

        Returns False without pager_duty installed (a tenant instance: the log line is the only signal)
        or when the incident itself cannot be opened (logged); it never raises, because the email change
        it follows must still be saved.
        """
        try:
            if "pager.incident" not in self.env:
                return False
            incidents = self.env["zero_sudo.security.utils"]._get_service_env(
                "pager_duty.user_pager_service_internal"
            )["pager.incident"]
            # Odoo 19's Many2many.write_real() re-checks res.partner read as the transaction's default
            # env, so the pager service account must be that env while it posts on the incident.
            transaction = incidents.env.transaction
            previous = transaction.default_env
            transaction.default_env = incidents.env
            try:
                incidents.report_incident(
                    {
                        "source": "Security notice: email change warning not sent",
                        "severity": "high",
                        "description": (
                            f"The security warning to the old address {masked_old_email} of user id {user.id} "
                            "was not sent after their email or login changed."
                        ),
                    }
                )
            finally:
                transaction.default_env = previous
            return True
        except Exception:  # audit-ignore-catch-all: reporting must not abort the email change this follows; the original failure is already logged
            _logger.exception("Could not open the pager incident for user id %s's unsent security warning", user.id)
            return False

    # [@ANCHOR: hams_base:COMM_res_users_write]
    def write(self, vals):
        """
        Override write to detect email/login changes and notify the old address.
        """
        if "login" in vals:
            vals = dict(vals, login=self._normalize_login(vals["login"]))
        # Pre-capture old emails for users being modified
        old_emails = {}
        if 'email' in vals or 'login' in vals:
            for user in self:
                old_emails[user.id] = user.email or user.login

        res = super().write(vals)

        # Process notifications after the write is successful
        if 'email' in vals or 'login' in vals:
            for user in self:
                old_email = old_emails.get(user.id)
                new_email = user.email or user.login

                if old_email and new_email and old_email.lower() != new_email.lower():
                    # Send an email to the OLD address warning them of the change
                    try:
                        # The whole block below runs
                        # inside `self.env.cr.savepoint()`, not just a bare
                        # try -- load-bearing, not decorative. This is a
                        # `for user in self:` loop: `_get_service_uid()`'s
                        # own SQL-backed uid lookup does a real Postgres
                        # `RAISE EXCEPTION` on a missing/disabled/non-service
                        # account (zero_sudo_get_service_uid() in
                        # zero_sudo/data/postgres_procedures.xml), which
                        # aborts the CURRENT transaction.
                        # `except Exception` alone would catch that for THIS
                        # user, but leave the transaction poisoned -- the
                        # NEXT user's own `mail.mail.create(...)` call (a
                        # real SQL INSERT) would then fail with
                        # `InFailedSqlTransaction`, cascading a single
                        # account's misconfiguration into every subsequent
                        # user in the same batch `write()` failing too, each
                        # logged as if IT had its own independent mail
                        # failure. The savepoint isolates each user's own
                        # attempt so one failure can't poison the next.
                        with self.env.cr.savepoint():
                            # user.name/old_email/new_email interpolated raw into HTML sent
                            # via mail.mail directly (not through message_post's
                            # own chatter-sanitization pipeline). Low real value
                            # to an attacker (only reaches the account's own old
                            # email address, a self-XSS shape), but escaped for
                            # the same defense-in-depth reason as the bounce
                            # notification in res_partner.py.
                            # The change may be made by an administrator or a service account: write in the member's language.
                            tenv = (user.with_context(lang=user.lang) if user.lang else user).env
                            mail_values = {
                                'subject': tenv._('Security Alert: Your HAMS Email Address was Changed'),
                                'body_html': tenv._(
                                    '<p>Hello %s,</p>'
                                    '<p>This is an automated security notification from HAMS.</p>'
                                    '<p>Your account email address has just been changed from <strong>%s</strong> to <strong>%s</strong>.</p>'
                                    '<p>If you made this change, no further action is required.</p>'
                                    '<p style="color: red;"><strong>If you did not authorize this change, please contact admin@hams.com immediately.</strong></p>'
                                ) % (
                                    html.escape(user.name or ''),
                                    html.escape(old_email or ''),
                                    html.escape(new_email or ''),
                                ),
                                'email_to': old_email,
                                # Counted in ham_base's separate security-mail pool, not the shared hourly cap.
                                'headers': repr({'X-Hams-Security-Mail': '1'}),
                                'email_from': self.env.company.catchall_formatted or self.env.company.email_formatted or 'admin@hams.com',
                            }
                            # The mail service account holds the mail.mail create ACL (the facility account does not)
                            svc_uid = self.env['zero_sudo.security.utils']._get_service_uid('zero_sudo.mail_service_internal')
                            # Queued, not sent here: the queue sends it after this transaction commits, so
                            # a rollback of the change also drops the alert (no alert for a change that never happened).
                            self.env['mail.mail'].with_user(svc_uid).create(mail_values)
                    except Exception as e:  # audit-ignore-catch-all
                        # mail.mail.send() can raise
                        # a variety of delivery exceptions (SMTP errors,
                        # socket/connection failures, Odoo's own
                        # MailDeliveryException) -- none of which are
                        # KeyError/ValueError -- and _get_service_uid() can
                        # raise AccessError. A real send failure here must
                        # not propagate out of write(): a transient
                        # mail-server outage would otherwise abort an
                        # otherwise-successful email/login change instead of
                        # just skipping the best-effort security notice.
                        _logger.exception("Failed to send security warning to old email %s: %s", mask_email(old_email), e)
                        # The member's only warning that someone changed their sign-in address is gone:
                        # an operator must see that, not just a log line.
                        self._report_security_notice_failure(user, mask_email(old_email))

        return res
