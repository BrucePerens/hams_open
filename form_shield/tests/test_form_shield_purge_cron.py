# SPDX-License-Identifier: AGPL-3.0-or-later
"""The rejection-counter purge cron: empty run, a bad retention setting, and a second run."""
from datetime import timedelta

from odoo import fields
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase
from odoo.tests.common import tagged


@tagged("post_install", "-at_install")
class TestFormShieldPurgeCron(HamsTransactionCase):
    # Tests [@ANCHOR: form_shield:cron_purge]

    def setUp(self):
        super().setUp()
        self.Rejection = self.env["form.shield.rejection"]
        self.today = fields.Date.today()

    def _row(self, form_id, age_days):
        return self.Rejection.create({"day": self.today - timedelta(days=age_days), "form_id": form_id, "reason": "x", "count": 1})

    def test_an_empty_run_returns_zero(self):
        self.Rejection.search([]).unlink()
        self.assertEqual(self.Rejection._cron_purge(), 0)

    def test_a_second_run_deletes_nothing_more(self):
        old, edge = self._row("purge-old", 200), self._row("purge-edge", 89)
        self.assertGreaterEqual(self.Rejection._cron_purge(), 1)
        self.assertFalse(old.exists())
        self.assertTrue(edge.exists())
        self.assertEqual(self.Rejection._cron_purge(), 0)
        self.assertTrue(edge.exists())

    def test_a_retention_setting_that_is_not_a_number_keeps_the_default(self):
        self.env["ir.config_parameter"].set_param("form_shield.retention_days", "ninety")
        old, edge = self._row("purge-bad-old", 200), self._row("purge-bad-edge", 89)
        self.Rejection._cron_purge()
        self.assertFalse(old.exists())
        self.assertTrue(edge.exists(), "a bad setting must not turn into delete-everything")

    def test_a_longer_retention_setting_is_honoured(self):
        self.env["ir.config_parameter"].set_param("form_shield.retention_days", "365")
        kept = self._row("purge-long", 200)
        self.Rejection._cron_purge()
        self.assertTrue(kept.exists())
