# -*- coding: utf-8 -*-
"""The DMARC purge cron: empty run, the batch cap, and a second run."""
from datetime import timedelta

from odoo import fields
from odoo.addons.hams_base.models import dmarc_report
from odoo.tests import common, tagged


@tagged("post_install", "-at_install")
class TestDmarcPurgeCron(common.TransactionCase):
    # Tests [@ANCHOR: hams_base:dmarc_report_purge]

    def setUp(self):
        super().setUp()
        self.Report = self.env["hams_base.dmarc.report"].with_user(self.env.ref("hams_base.user_dmarc_purge_service"))

    def _aged(self, n, days):
        rows = self.env["hams_base.dmarc.report"].create([{"org_name": "purge.cron", "report_id": "r%s-%d" % (days, i)} for i in range(n)])
        self.env.cr.execute("UPDATE hams_base_dmarc_report SET create_date = %s WHERE id IN %s",
                            (fields.Datetime.now() - timedelta(days=days), tuple(rows.ids)))
        self.env.invalidate_all()
        return rows

    def test_an_empty_run_returns_zero(self):
        self.Report.search([]).unlink()
        self.assertEqual(self.Report._cron_purge_old_reports(), 0)

    def test_the_batch_cap_leaves_the_rest_for_the_next_run_and_a_second_pass_ends(self):
        self.Report.search([]).unlink()
        original = dmarc_report._PURGE_BATCH
        dmarc_report._PURGE_BATCH = 2
        self.addCleanup(setattr, dmarc_report, "_PURGE_BATCH", original)
        old = self._aged(5, 400)
        recent = self._aged(1, dmarc_report.DMARC_RETENTION_DAYS - 1)
        self.assertEqual([self.Report._cron_purge_old_reports() for _ in range(4)], [2, 2, 1, 0])
        self.assertFalse(old.exists())
        self.assertTrue(recent.exists())
