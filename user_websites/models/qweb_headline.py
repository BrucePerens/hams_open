# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
# -*- coding: utf-8 -*-
from markupsafe import Markup

from odoo import api, models


# [@ANCHOR: user_websites:qweb_headline]
# Verified by [@ANCHOR: test_headline_widget_renders_rich_title]
class IrQwebFieldHeadline(models.AbstractModel):
    """t-options="{'widget': 'headline'}" on a blog post's t-field="...name": shows the title with its bold and italic
    (name_html, cleaned when stored) when it has any, else the plain name. The element, its edit attributes and every
    other inherit that matches it stay as they are."""
    _name = "ir.qweb.field.headline"
    _description = "Qweb Field Headline"
    _inherit = ["ir.qweb.field"]

    @api.private
    @api.model
    def record_to_html(self, record, field_name, options):
        # [@ANCHOR: user_websites:fn_headline_record_to_html]
        # Verified by [@ANCHOR: test_headline_widget_renders_rich_title]
        if record and record.name_html:
            return Markup(record.name_html)
        return super().record_to_html(record, field_name, options)
