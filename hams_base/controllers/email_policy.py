# -*- coding: utf-8 -*-
from odoo import http

# [@ANCHOR: hams_base_email_policy_email_policy_controller]
class EmailPolicyController(http.Controller):
    # [@ANCHOR: hams_base:COMM_email_policy_route]
    @http.route('/email-policy', type='http', auth='public', website=True, sitemap=True)
    def email_policy(self, **kw):
        return http.request.render('hams_base.email_policy_template')
