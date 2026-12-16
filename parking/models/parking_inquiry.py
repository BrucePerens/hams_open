# SPDX-License-Identifier: AGPL-3.0-or-later
from datetime import timedelta

from odoo import api, fields, models


# [@ANCHOR: parking_parking_inquiry_parking_inquiry]
class ParkingInquiry(models.Model):
    _name = "parking.inquiry"
    _description = "Inquiry about a for-sale domain"
    _order = "create_date desc"

    domain_id = fields.Many2one("parking.domain", required=True, ondelete="cascade", index=True)
    name = fields.Char()
    email = fields.Char(required=True)
    message = fields.Text(required=True)
    ip_hash = fields.Char(index=True, help="Keyed hash of the visitor address, for rate limiting only.")

    # [@ANCHOR: parking:COMM_inquiry_purge_old]
    # Verified by [@ANCHOR: parking:COMM_test_purge_old_inquiries]
    @api.model
    def _cron_purge_old(self):
        """Delete inquiries older than parking.inquiry_retention_days (default 365), at most 10000 a run."""
        raw = self.env["ir.config_parameter"]._get_param("parking.inquiry_retention_days")
        try:
            days = int(raw)
        except (TypeError, ValueError):
            days = 365
        if days < 1:
            days = 365
        old = self.search([("create_date", "<", fields.Datetime.now() - timedelta(days=days))], limit=10000)
        old.unlink()
        return len(old)
