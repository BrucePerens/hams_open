# SPDX-License-Identifier: AGPL-3.0-or-later

"""The glossary linker is called from Python only (the QWeb helper and the provider), so it is `@api.private`."""
from odoo.exceptions import AccessError
from odoo.service.model import get_public_method
from odoo.tests.common import tagged

from odoo.addons.zero_sudo.tests.common import HamsTransactionCase


@tagged("post_install", "-at_install")
class TestGlossaryLinkIsPrivate(HamsTransactionCase):
    # Tests [@ANCHOR: knowledge:glossary_provider_link]
    def test_methods_cannot_be_called_over_rpc(self):
        for model, name in [('knowledge.glossary', 'link')]:
            with self.subTest(model=model, method=name):
                with self.assertRaises(AccessError):
                    get_public_method(self.env[model], name)
