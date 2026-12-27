# SPDX-License-Identifier: AGPL-3.0-or-later

"""The tenant sitemap's routing map is built by Python only, so `routing_map` is `@api.private`."""
from odoo.exceptions import AccessError
from odoo.service.model import get_public_method
from odoo.tests.common import tagged

from odoo.addons.zero_sudo.tests.common import HamsTransactionCase


@tagged("post_install", "-at_install")
class TestRoutingMapIsPrivate(HamsTransactionCase):
    # Tests [@ANCHOR: tenant_sites:tenant_sitemap_routing_map]
    def test_methods_cannot_be_called_over_rpc(self):
        for model, name in [('ir.http', 'routing_map')]:
            with self.subTest(model=model, method=name):
                with self.assertRaises(AccessError):
                    get_public_method(self.env[model], name)
