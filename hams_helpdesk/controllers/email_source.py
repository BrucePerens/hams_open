# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""The original email of a ticket, shown to staff as inert text. The mail is hostile input (often phishing), so it is
only ever sent as text/plain with nosniff and a sandboxing policy: no HTML, no links, nothing that runs."""

import base64

from odoo import http
from odoo.http import request


# [@ANCHOR: hams_helpdesk:struct_email_source_controller]
class HelpdeskEmailSource(http.Controller):
    # [@ANCHOR: hams_helpdesk:email_source_route]
    @http.route("/helpdesk/ticket/<int:ticket_id>/source", type="http", auth="user", methods=["GET"], readonly=True)
    def email_source(self, ticket_id):
        user = request.env.user
        if not (user.has_group("hams_helpdesk.group_helpdesk_user") or user.has_group("base.group_system")):
            raise request.not_found()
        # search(), not browse(): the record rules decide which tickets this staff member may see.
        ticket = request.env["hams_helpdesk.ticket"].search([("id", "=", ticket_id)], limit=1)
        if not ticket.raw_email:
            raise request.not_found()
        # Undecodable bytes become U+FFFD: the page is always valid UTF-8, so no browser guesses another charset.
        text = base64.b64decode(ticket.raw_email).decode("utf-8", errors="replace")
        return request.make_response(text.encode("utf-8"), headers=[
            ("Content-Type", "text/plain; charset=utf-8"),
            ("X-Content-Type-Options", "nosniff"),
            ("Content-Security-Policy", "default-src 'none'; sandbox"),
            ("Content-Disposition", "inline"),
            ("Cache-Control", "no-store"),
        ])
