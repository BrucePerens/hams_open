# SPDX-License-Identifier: AGPL-3.0-or-later
from odoo import api, models
from odoo.exceptions import ValidationError

SERVICE_XMLID = "tenant_sites.user_tenant_sites_service"


# [@ANCHOR: tenant_sites:struct_routing_domain]
class TenantSitesRoutingDomain(models.Model):
    _inherit = "edge.routing.domain"

    # [@ANCHOR: tenant_sites:edge_domain_not_a_site_host]
    # Verified by [@ANCHOR: tenant_sites:test_a_custom_domain_cannot_be_a_tenant_or_main_site_hostname]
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
