# SPDX-License-Identifier: AGPL-3.0-or-later

"""`message_subscribe` on a ticket is the chatter's RPC call; the override keeps it RPC-callable with `@public_rpc`."""
from odoo.tests.common import tagged

from odoo.addons.zero_sudo.rpc_public import MARK
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase


@tagged("post_install", "-at_install")
class TestTicketSubscribeDeclared(HamsTransactionCase):
    # Tests [@ANCHOR: hams_helpdesk:portal_no_subscribing_others]
    def test_methods_are_declared_rpc_by_design(self):
        for model, name in [('hams_helpdesk.ticket', 'message_subscribe')]:
            with self.subTest(model=model, method=name):
                defined = [cls.__dict__[name] for cls in type(self.env[model]).mro() if name in cls.__dict__]
                self.assertTrue(any(getattr(function, MARK, None) is not None for function in defined))
