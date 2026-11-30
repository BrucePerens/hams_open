# SPDX-License-Identifier: AGPL-3.0-or-later
import hashlib
import secrets
from odoo import _, api, fields, models
from odoo.exceptions import AccessError
from odoo.addons.zero_sudo import public_rpc

# The token is a credential (it travels in the URL): only administrators and the webhook service
# account may read it, not every internal user.
_TOKEN_GROUPS = 'base.group_system,ses_webhook.group_ses_webhook_service'


# [@ANCHOR: ses_webhook_ses_webhook_domain_ses_webhook_domain]
class SesWebhookDomain(models.Model):
    _name = 'ses.webhook.domain'
    _description = 'SES Webhook Domain Configuration'
    
    name = fields.Char(string='Domain Name', required=True, help="E.g., example.com")
    # Only the SHA-256 of the token is stored (it is 192 random bits, so a plain hash leaves nothing to brute force): a database
    # read cannot yield a working webhook URL. The URL is shown once, by action_new_webhook_url().
    secret_token_hash = fields.Char(
        string='Secret Token Hash', required=True, copy=False, index=True, groups=_TOKEN_GROUPS,
        default=lambda self: self._token_hash(secrets.token_urlsafe(24)),
    )
    topic_arn = fields.Char(string='Expected SNS Topic ARN', help="When set, only messages signed for this SNS topic are accepted. Leave empty to accept any topic.")
    company_id = fields.Many2one('res.company', string='Tenant (Company)', required=True, default=lambda self: self.env.company)
    log_ids = fields.One2many('ses.webhook.log', 'domain_id', string='Logs')

    # [@ANCHOR: ses_webhook:secret_token_hash]
    @staticmethod
    def _token_hash(token):
        """The SHA-256 hex of a webhook token, the only form of it that is stored."""
        return hashlib.sha256((token or '').encode('utf-8')).hexdigest()

    # [@ANCHOR: ses_webhook:COMM_action_new_webhook_url]
    @public_rpc
    def action_new_webhook_url(self):
        """Replaces the domain's token with a new one and shows the webhook URL containing it once (a sticky notice);
        the old URL stops working at once. The URL cannot be shown again, because only the hash is kept."""
        self.ensure_one()
        if not self.env.user.has_group('base.group_system'):
            raise AccessError(_("Only administrators can create a webhook URL."))
        token = secrets.token_urlsafe(24)
        self.write({'secret_token_hash': self._token_hash(token)})
        base_url = self.env['zero_sudo.security.utils']._get_system_param('web.base.url')
        return {
            'type': 'ir.actions.client',
            'tag': 'display_notification',
            'params': {
                'title': _("Webhook URL (shown once)"),
                'message': f"{base_url}/mail/webhook/sns?token={token}",
                'type': 'warning',
                'sticky': True,
            },
        }

    _name_uniq = models.Constraint("UNIQUE(name)", "The domain name must be unique!")
    _token_uniq = models.Constraint("UNIQUE(secret_token_hash)", "The secret token must be unique!")

    # [@ANCHOR: ses_webhook:COMM_domain_create]
    @api.model_create_multi
    def create(self, vals_list):
        # A caller (a test, an import) may still hand over a plain `secret_token`; only its hash is stored.
        vals_list = [
            {**{k: v for k, v in vals.items() if k != 'secret_token'}, 'secret_token_hash': self._token_hash(vals['secret_token'])}
            if 'secret_token' in vals else vals
            for vals in vals_list
        ]
        records = super().create(vals_list)
        records._sync_service_account_companies()
        return records

    # [@ANCHOR: ses_webhook:COMM_domain_write]
    def write(self, vals):
        res = super().write(vals)
        if 'company_id' in vals:
            self._sync_service_account_companies()
        return res

    # [@ANCHOR: ses_webhook:COMM_sync_service_account_companies]
    def _sync_service_account_companies(self):
        # webhook_api.py's service account (with_user(), in place of the
        # .sudo() this used to need) must be a company_ids member of every
        # tenant with a configured domain, or with_company(domain.company_id)
        # raises AccessError inside message_process() for any company that
        # isn't -- Environment.company/.companies validate allowed_company_ids
        # against the acting user's own company_ids whenever the environment
        # isn't sudoed (odoo/orm/environments.py). Keeps that membership
        # growing with real tenant onboarding; never a hardcoded count.
        svc_uid = self.env['zero_sudo.security.utils']._get_service_uid(
            'ses_webhook.user_ses_webhook_service_internal'
        )
        svc_user = self.env['res.users'].browse(svc_uid)
        missing = self.mapped('company_id') - svc_user.company_ids
        if missing:
            svc_user.write({'company_ids': [(4, c.id) for c in missing]})
