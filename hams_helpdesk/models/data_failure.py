# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Data read and write failures become tickets (``zero_sudo.data.failure``), through the same
fingerprint, rate limit and own-cursor writer as unhandled exceptions (exception_fingerprint.py): a
rolled-back transaction does not lose the ticket, a repeat only counts, and a failure to write it is
logged at error and never reported again.
"""

from odoo import api, models

from . import exception_scrub as scrub
from .exception_fingerprint import report_event


# [@ANCHOR: hams_helpdesk_data_failure_data_failure]
class ZeroSudoDataFailure(models.AbstractModel):
    _inherit = "zero_sudo.data.failure"

    # [@ANCHOR: hams_helpdesk:data_failure_open_ticket]
    @api.model
    def _open_ticket(self, site, problem, exc, uid):
        module = site.split(".", 1)[0]
        problem = scrub.scrub_text(problem, strict=False)[:200]
        type_name = "data.failure"
        lines = [f"Data read or write failure at: {site}", f"Problem: {problem}"]
        if exc is not None:
            type_name, _module, _frame = scrub.describe(exc)
            lines.append(scrub.scrubbed_trace(exc))
        return report_event(
            self.env.registry,
            "data",
            type_name,
            module,
            f"{site}: {problem}",
            f"data:{site}",
            "\n".join(lines),
            f"{problem} ({site})",
            uid=uid,
        )
