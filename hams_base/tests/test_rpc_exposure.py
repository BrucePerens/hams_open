# SPDX-License-Identifier: AGPL-3.0-or-later

"""`message_post` and `message_subscribe` are the chatter's RPC calls; the override keeps them RPC-callable with `@public_rpc` (same callers as the old listing)."""
from odoo.tests.common import tagged

from odoo.addons.zero_sudo.rpc_public import MARK
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase


@tagged("post_install", "-at_install")
class TestChatterOverridesDeclared(HamsTransactionCase):
    # Tests [@ANCHOR: hams_base:member_message_post]
    # Tests [@ANCHOR: hams_base:member_message_subscribe]
    def test_methods_are_declared_rpc_by_design(self):
        for model, name in [('mail.thread', 'message_post'), ('mail.thread', 'message_subscribe')]:
            with self.subTest(model=model, method=name):
                defined = [cls.__dict__[name] for cls in type(self.env[model]).mro() if name in cls.__dict__]
                self.assertTrue(any(getattr(function, MARK, None) is not None for function in defined))
