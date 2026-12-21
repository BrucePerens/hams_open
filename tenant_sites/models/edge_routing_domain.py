# SPDX-License-Identifier: AGPL-3.0-or-later
from odoo import api, models
from odoo.exceptions import ValidationError

SERVICE_XMLID = "tenant_sites.user_tenant_sites_service"


class TenantSitesRoutingDomain(models.Model):
    _inherit = "edge.routing.domain"

    @api.constrains("name")
    def _check_not_a_site_host(self):
        """A member's custom domain must not be a name that a tenant website or the main site already answers for."""
        service = self.env["zero_sudo.security.utils"]._get_service_env(SERVICE_XMLID)
        names = {record.name.strip().lower() for record in self if record.name}
        taken = set(service["tenant.site.host"].search([("name", "in", list(names))]).mapped("name"))
        taken |= set(service["tenant.site.own.host"].search([("name", "in", list(names))]).mapped("name"))
        for record in self:
            if record.name and record.name.strip().lower() in taken:
                raise ValidationError(
                    self.env._("%s is already a hostname of a tenant website or of the main site.", record.name)
                )
