# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""A delivery id claimed by a simultaneous request is rerun (ConcurrencyError), not a database error.

The other request's claim is already there but this request's snapshot cannot see it, so the count is patched to
find nothing and the create meets UNIQUE(name)."""
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase
from odoo.exceptions import ConcurrencyError
from odoo.tests.common import tagged


@tagged("post_install", "-at_install")
class TestGithubDeliveryClaimRace(HamsTransactionCase):
    # Tests [@ANCHOR: hams_helpdesk:COMM_github_delivery_claim]
    def test_claim_lost_to_a_simultaneous_request_is_rerun(self):
        Delivery = self.env["hams_helpdesk.github_delivery"]
        self.assertTrue(Delivery._claim("race-1"))
        self.safe_patch_object(type(Delivery), "search_count", return_value=0)
        with self.assertRaises(ConcurrencyError):
            Delivery._claim("race-1")
