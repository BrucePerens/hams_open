# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

import logging
from datetime import timedelta

import redis

from odoo import _, fields, http
from odoo.http import request
from odoo.addons.distributed_redis_cache.redis_pool import expiring_counter, get_redis_connection
from odoo.addons.portal.controllers.portal import CustomerPortal, pager as portal_pager

# docs/proposals/CHILD_SAFETY_COMMUNICATIONS_CONSENT.md, section G / Phase 8. models/
# helpdesk_ticket.py's own _CSAM_TICKET_TYPE, not imported directly (this controller has no
# other reason to import that model's Python module, and the two already drift-check against
# each other structurally: this set is a subset of the model's own real selection values,
# re-validated against it below, so a stale/renamed value here would simply stop being offered
# rather than silently breaking). portal_
# ticket_new/portal_ticket_submit below validate an untrusted ticket_type only by checking
# membership in the model's FULL selection list -- with no exclusion, any logged-in portal user
# could pick this category from the public /my/tickets/new dropdown (or POST it directly,
# bypassing the dropdown entirely) and trigger the forced-Critical-priority, notify-every-
# helpdesk-manager path meant for a trusted internal flag (bot self-reporting, the Official
# Observer, or _ncmec_report_ticket_for_recording), not for an ordinary member's own report.
_PORTAL_EXCLUDED_TICKET_TYPES = {"csam_enticement_trafficking", "server_exception"}
# The partner of a mandatory-report ticket is the REPORTED member (see _ncmec_assemble_report_packet): that member must never
# see, open or close the ticket, so these pages treat it as not theirs. The portal ir.rule says the same for direct reads.
_CSAM_TICKET_TYPE = "csam_enticement_trafficking"
# A ticket in the spam stage came from mail the filter doubted: its sender may have forged this member's address, so the
# member must not be shown the sender's text (or be able to act on it). Staff can still recover it.
_SPAM_STAGE = "spam"
# Longest title, description and callsign a portal form may store (a POST body is caller-controlled).
_TICKET_NAME_MAX = 200
_TICKET_DESCRIPTION_MAX = 20000
_TICKET_CALLSIGN_MAX = 20
# Most tickets one member may open from the portal in an hour: every ticket notifies the helpdesk staff.
TICKETS_PER_HOUR = 20
_logger = logging.getLogger(__name__)


# [@ANCHOR: hams_helpdesk:portal_submit_rate_limited]
# Verified by [@ANCHOR: hams_helpdesk:test_a_member_over_the_hourly_ticket_limit_creates_nothing_and_is_told_to_wait]
def _ticket_rate_limited(user_id):
    """True when this member has already opened TICKETS_PER_HOUR tickets this hour. Fails open on a Redis error."""
    try:
        client = get_redis_connection(request.env)
        return expiring_counter(client, f"hams_helpdesk:portal_submit:{request.env.cr.dbname}:{user_id}", 3600) > TICKETS_PER_HOUR
    except redis.RedisError as error:
        _logger.info("Portal ticket rate limiter unavailable, the ticket is accepted: %r", error)
        return False


# [@ANCHOR: hams_helpdesk_portal_helpdesk_portal]
class HelpdeskPortal(CustomerPortal):

    # [@ANCHOR: hams_helpdesk:COMM_prepare_home_portal_values]
    def _prepare_home_portal_values(self, counters):
        values = super()._prepare_home_portal_values(counters)
        if "ticket_count" in counters:
            utils = request.env["zero_sudo.security.utils"]
            svc_uid = utils._get_service_uid("hams_helpdesk.user_helpdesk_service")
            domain = [("partner_id", "=", request.env.user.partner_id.id), ("ticket_type", "!=", _CSAM_TICKET_TYPE), ("stage", "!=", _SPAM_STAGE)]
            try:
                req_website = request.website
            except (AttributeError,):
                req_website = False

            company_id = req_website.company_id.id if req_website else request.env.company.id
            if req_website:
                domain += [("website_id", "in", [False, req_website.id])]
            
            values["ticket_count"] = (
                request.env["hams_helpdesk.ticket"]
                .with_user(svc_uid)
                .with_company(company_id)
                .search_count(domain)
            )
        return values

    @http.route(
        ["/my/tickets", "/my/tickets/page/<int:page>"],
        type="http",
        auth="user",
        website=True,
    )
    # [@ANCHOR: hams_helpdesk:portal_my_tickets]
    def portal_my_tickets(self, page=1, **kw):
        # Verified by [@ANCHOR: test_06_multi_website_awareness_logic]
        values = self._prepare_portal_layout_values()
        utils = request.env["zero_sudo.security.utils"]
        svc_uid = utils._get_service_uid("hams_helpdesk.user_helpdesk_service")
        try:
            req_website = request.website
        except (AttributeError,):
            req_website = False
            
        company_id = req_website.company_id.id if req_website else request.env.company.id
        Ticket = request.env["hams_helpdesk.ticket"].with_user(svc_uid).with_company(company_id)

        domain = [("partner_id", "=", request.env.user.partner_id.id), ("ticket_type", "!=", _CSAM_TICKET_TYPE), ("stage", "!=", _SPAM_STAGE)]
        if req_website:
            domain += [("website_id", "in", [False, req_website.id])]

        ticket_count = Ticket.search_count(domain)
        pager = portal_pager(url="/my/tickets", total=ticket_count, page=page, step=20)
        tickets = Ticket.search(
            domain, limit=20, offset=pager["offset"], order="create_date desc, id desc"
        )

        values.update(
            {
                "tickets": tickets,
                "page_name": "ticket",
                "pager": pager,
                "default_url": "/my/tickets",
            }
        )
        return request.render("hams_helpdesk.portal_my_tickets", values)

    # [@ANCHOR: hams_helpdesk:COMM_portal_ticket_detail]
    @http.route(["/my/ticket/<int:ticket_id>"], type="http", auth="user", website=True)
    def portal_ticket_detail(self, ticket_id, **kw):
        utils = request.env["zero_sudo.security.utils"]
        svc_uid = utils._get_service_uid("hams_helpdesk.user_helpdesk_service")
        try:
            req_website = request.website
        except (AttributeError,):
            req_website = False
            
        company_id = req_website.company_id.id if req_website else request.env.company.id
        ticket_sudo = (
            request.env["hams_helpdesk.ticket"].with_user(svc_uid).with_company(company_id).browse(ticket_id)
        )

        if (
            not ticket_sudo.exists()
            or ticket_sudo.partner_id != request.env.user.partner_id
            or ticket_sudo.ticket_type == _CSAM_TICKET_TYPE
            or ticket_sudo.stage == _SPAM_STAGE
        ):
            return request.redirect("/my")

        if (
            req_website
            and ticket_sudo.website_id
            and ticket_sudo.website_id != req_website
        ):
            return request.redirect("/my")

        values = {
            "ticket": ticket_sudo.with_user(request.env.user),
            "page_name": "ticket_detail",
        }
        return request.render("hams_helpdesk.portal_ticket_detail", values)

    @http.route(
        ["/my/ticket/<int:ticket_id>/close"],
        type="http",
        auth="user",
        methods=["POST"],
        website=True,
        csrf=True,
    )
    # [@ANCHOR: hams_helpdesk:COMM_portal_ticket_close]
    def portal_ticket_close(self, ticket_id, **kw):
        utils = request.env["zero_sudo.security.utils"]
        svc_uid = utils._get_service_uid("hams_helpdesk.user_helpdesk_service")
        try:
            req_website = request.website
        except (AttributeError,):
            req_website = False
            
        company_id = req_website.company_id.id if req_website else request.env.company.id
        ticket_sudo = (
            request.env["hams_helpdesk.ticket"].with_user(svc_uid).with_company(company_id).browse(ticket_id)
        )

        if (
            not ticket_sudo.exists()
            or ticket_sudo.partner_id != request.env.user.partner_id
            or ticket_sudo.ticket_type == _CSAM_TICKET_TYPE
            or ticket_sudo.stage == _SPAM_STAGE
        ):
            return request.redirect("/my")

        if req_website and ticket_sudo.website_id and ticket_sudo.website_id != req_website:
            return request.redirect("/my")  # the ticket page refuses a ticket of another website; closing it must too

        ticket_sudo.with_user(request.env.user).action_portal_close()
        return request.redirect("/my/ticket/%s" % ticket_id)

    @http.route(["/my/tickets/new"], type="http", auth="user", website=True)
    # [@ANCHOR: hams_helpdesk:COMM_portal_ticket_new]
    def portal_ticket_new(self, form=None, error=None, **kw):
        # A Prospective Ham/SWL user (a real, site-offered signup option
        # specifically for users studying for their license, i.e. by
        # definition without a callsign yet) must not get a raw 400 Bad
        # Request ("Callsign is required.") with no way back. That would
        # contradict the rest of this same flow -- the form template's own callsign
        # field is labeled "Your callsign (if applicable)", and
        # portal_ticket_submit()/helpdesk_ticket.create() both already
        # handle a missing callsign gracefully (fall back to empty, no
        # required=True on the model field). Nothing downstream needed
        # this check, so it is not enforced.
        callsign = request.env.user.partner_id.callsign
        # A caller (e.g. ham_shack/data/local_relay_guide.html's own "report a bug" link)
        # can deep-link straight into a specific category via ?ticket_type=hams_local_relay.
        # Validated against the model's own real selection values here, not trusted blindly
        # from a query string -- an unrecognized value falls back to the field's own
        # "general" default rather than being passed through to the template/create() call.
        full_selection = request.env["hams_helpdesk.ticket"]._fields["ticket_type"].selection
        portal_selection = [
            (value, label)
            for value, label in full_selection
            if value not in _PORTAL_EXCLUDED_TICKET_TYPES
        ]
        valid_types = dict(portal_selection)
        # ?form=x arrives as a string; the form dict only ever comes from portal_ticket_submit.
        form = form if isinstance(form, dict) else {}
        requested_type = form.get("ticket_type") or kw.get("ticket_type")
        default_ticket_type = requested_type if requested_type in valid_types else "general"
        return request.render(
            "hams_helpdesk.portal_ticket_new",
            {
                "page_name": "ticket_new",
                "default_callsign": form["callsign"] if "callsign" in form else callsign,
                "default_ticket_type": default_ticket_type,
                "form": form,
                "error": error,
                "ticket_type_selection": portal_selection,
            },
        )

    @http.route(
        ["/my/tickets/submit"],
        type="http",
        auth="user",
        methods=["POST"],
        website=True,
        csrf=True,
    )
    def portal_ticket_submit(self, name=None, description=None, callsign=None, ticket_type=None, **kw):
        # Verified by [@ANCHOR: helpdesk_portal_tour]
        name = (name or "").strip()
        if not name:
            # [@ANCHOR: hams_helpdesk:portal_submit_blank_subject]
            # Verified by [@ANCHOR: hams_helpdesk:test_a_blank_subject_keeps_what_was_typed]
            return self.portal_ticket_new(
                form={"description": description or "", "callsign": callsign or "", "ticket_type": ticket_type or ""},
                error=_("Give the ticket a subject."),
            )

        if _ticket_rate_limited(request.env.user.id):
            return request.make_response(_("You are opening tickets too quickly. Please try again later."), status=429)

        utils = request.env["zero_sudo.security.utils"]
        svc_uid = utils._get_service_uid("hams_helpdesk.user_helpdesk_service")

        # Same real-selection-value validation as portal_ticket_new's own GET handler --
        # a portal POST body is caller-controlled, so re-check here too rather than
        # trusting the hidden form field wasn't tampered with; an unrecognized value
        # falls back to the model field's own "general" default.
        valid_ticket_types = {
            value: label
            for value, label in request.env["hams_helpdesk.ticket"]._fields["ticket_type"].selection
            if value not in _PORTAL_EXCLUDED_TICKET_TYPES
        }
        if ticket_type not in valid_ticket_types:
            ticket_type = "general"

        try:
            req_website = request.website
        except (AttributeError,):
            req_website = False

        company_id = (
            req_website.company_id.id
            if req_website
            else request.env.company.id
        )

        vals = {
            "name": name[:_TICKET_NAME_MAX],
            "description": (description or "")[:_TICKET_DESCRIPTION_MAX],
            "callsign": (callsign or "")[:_TICKET_CALLSIGN_MAX] or request.env.user.partner_id.callsign,
            "ticket_type": ticket_type,
            "partner_id": request.env.user.partner_id.id,
            "website_id": req_website.id if req_website else False,
            "company_id": company_id,
        }
        clean_ctx = dict(request.env.context)
        clean_ctx.pop("prefetch_fields", None)
        svc_env = (
            request.env["hams_helpdesk.ticket"].with_context(**clean_ctx).with_user(svc_uid).with_company(company_id).env
        )
        # [@ANCHOR: hams_helpdesk:portal_submit_service_default_env]
        # Odoo 19's Many2many.write_real() re-runs the res.partner "read" check on mail.message.partner_ids
        # as transaction.default_env.uid -- here the submitting member, who cannot read the assigned
        # agent's partner -- and ignores the with_user() above. The failure is
        # "Failed to write field mail.message.partner_ids"; see security/mail_ingest_security.xml for the
        # mechanism. The ticket's notification recipients are chosen by the helpdesk service routing, never
        # by the submitter, so for the duration of this one create the transaction's default env is the
        # helpdesk service account (what the RPC dispatcher does for service callers). Restored in finally.
        transaction = request.env.transaction
        previous_default_env = transaction.default_env
        transaction.default_env = svc_env
        try:
            # [@ANCHOR: hams_helpdesk:portal_submit_idempotent]
            # Verified by [@ANCHOR: hams_helpdesk:test_a_double_submit_opens_one_ticket]
            # A double-click or a browser retry posts the form twice: this member's ticket with the same subject from the last
            # few minutes (the description is stored as sanitised HTML, so it is not compared) is the same request, so the member is sent to it and the helpdesk sees one ticket.
            ticket = svc_env["hams_helpdesk.ticket"].search(
                [("partner_id", "=", vals["partner_id"]), ("name", "=", vals["name"]),
                 ("create_date", ">=", fields.Datetime.now() - timedelta(minutes=10))],
                limit=1,
            ) or svc_env["hams_helpdesk.ticket"].create(vals)
        finally:
            transaction.default_env = previous_default_env
        return request.redirect("/my/ticket/%s" % ticket.id)
