# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""The one call for a read or write of data that failed, or came up missing, where the code carries on.

Code that would otherwise swallow such a failure (an ``except`` that returns a default, a record that
should exist and does not, an error answer that is skipped) calls
``env["zero_sudo.data.failure"]._report(site, problem, exc=..., uid=...)``. With ``hams_helpdesk``
installed it becomes a ticket, one per failure with an occurrence count (see
``hams_helpdesk/models/data_failure.py``); without it, an ERROR log line.

Normal conditions (a new member with no location yet, a lookup whose "not found" is an answer) are not
failures: do not call this for them.
"""

import logging

from odoo import api, models

_logger = logging.getLogger("zero_sudo.data_failure")


# [@ANCHOR: zero_sudo:data_failure_model]
class ZeroSudoDataFailure(models.AbstractModel):
    _name = "zero_sudo.data.failure"
    _description = "Report of a data read or write failure"

    # [@ANCHOR: zero_sudo:data_failure_report]
    @api.model
    def _report(self, site, problem, exc=None, uid=None):
        """Reports one failure. Returns True when the ticket was written now (False when an earlier
        report of the same failure still covers it, or it could not be written). Never raises.

        ``site`` is a fixed code identifier, "<addon>.<model or file>.<method>". ``problem`` is a fixed
        phrase from the code saying what failed: never a value, name, callsign, address or other
        data, since the pair identifies the failure and is written into the ticket. ``exc`` is the
        exception that was caught, if any. ``uid`` is the res.users id affected (default: the
        current user), the only personal datum recorded."""
        try:
            # WARNING, not ERROR: the ticket is the report.
            _logger.warning("Data failure at %s: %s (%s)", site, problem, type(exc).__name__ if exc else "no exception")
            return self._open_ticket(site, problem, exc, uid or self.env.uid)
        except Exception as error:  # audit-ignore-catch-all: Tested by [@ANCHOR: zero_sudo:test_data_failure_never_raises]
            _logger.error("Could not report the data failure at %s: %r", site, error, exc_info=True)
            return False

    # [@ANCHOR: zero_sudo:data_failure_open_ticket]
    @api.model
    def _open_ticket(self, site, problem, exc, uid):
        """Overridden by hams_helpdesk. With no ticket system the failure is logged as an error."""
        _logger.error("No helpdesk to take a ticket for the data failure at %s: %s", site, problem, exc_info=exc)
        return False
