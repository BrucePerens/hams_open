# Copyright © Bruce Perens K6BP. AGPL-3.0.
"""One choke point for stranger-written text on a ticket.

Every path that creates or edits a hams_helpdesk ticket or posts a ticket message (portal form, mail
ingest, JSON-2 API, GitHub webhook, the simulated-band report, forum, classifieds, DMCA and other
report flows in other modules) ends in create(), write() or message_post() on the ticket. This mixin
overrides all three, so a new path cannot forget the filter. See untrusted_text.py for the filter and
docs/security/TICKET_PROMPT_INJECTION.md for the policy.
"""

import json
import logging
from email.utils import parseaddr

from markupsafe import Markup

from odoo import api, fields, models

from . import untrusted_text as ut
from .inbound_spam_filter import failed_sender_authentication
from .mail_thread_untrusted import stash_for
from odoo.addons.zero_sudo import public_rpc

_logger = logging.getLogger(__name__)

# field name -> (max characters, kind). The kind is "html" or "text".
# Bot self-report safety tickets rely on these caps: # Verified by [@ANCHOR: test_ai_safety_bot_ticket_text_is_cleaned_and_capped]
UNTRUSTED_FIELDS = {
    "name": (300, "text"),
    "description": (50000, "html"),
    "callsign": (40, "text"),
    "ncmec_contact_email": (254, "text"),
    "ncmec_contact_phone": (40, "text"),
}
MESSAGE_BODY_LIMIT = 50000
SUSPICION_FIELDS = ("suspicion_score", "suspicious", "suspicion_removed", "suspicion_log_ids")
RAW_EVIDENCE_LIMIT = 100000


# [@ANCHOR: hams_helpdesk_untrusted_mixin_hams_helpdesk_untrusted_mixin]
class HamsHelpdeskUntrustedMixin(models.AbstractModel):
    _name = "hams_helpdesk.untrusted.mixin"
    _description = "Untrusted text filter for tickets"

    # Other modules extend this to filter their own free-text fields too: override and add to the dict.
    # [@ANCHOR: hams_helpdesk:untrusted_field_specs]
    @api.model
    def _untrusted_field_specs(self):
        return dict(UNTRUSTED_FIELDS)

    # [@ANCHOR: hams_helpdesk:untrusted_filter_vals]
    @api.model
    def _untrusted_filter_vals(self, vals):
        """(new vals, [(field, Result)], {field: raw original}) with every untrusted field filtered."""
        vals = dict(vals)
        for key in SUSPICION_FIELDS:
            vals.pop(key, None)  # nothing a caller sends may set these
        results = []
        raw = {}
        specs = self._untrusted_field_specs()
        for fname, (limit, kind) in specs.items():
            value = vals.get(fname)
            if not value or not isinstance(value, str):
                continue
            result = ut.sanitize_html(value, limit, fname) if kind == "html" else ut.scan_text(value, limit, fname)
            if kind == "html":
                new_value = result.text
            else:
                new_value = result.text.replace("\n", " ") if fname in ("name", "callsign") else result.text
            if new_value != value:
                raw[fname] = str(value)[:RAW_EVIDENCE_LIMIT]
            vals[fname] = Markup(new_value) if kind == "html" else new_value
            results.append((fname, result))
        return vals, results, raw

    # [@ANCHOR: hams_helpdesk:untrusted_summary]
    @api.model
    def _untrusted_summary(self, results, extra_parts=()):
        findings, removed, score = ut.merge([r for _f, r in results])
        findings.extend(ut.scan_concatenation([r.plain for _f, r in results] + list(extra_parts)))
        score += sum(f["weight"] for f in findings if f["vector"].startswith("split_"))
        return findings, removed, min(score, 100)

    # [@ANCHOR: hams_helpdesk:untrusted_record]
    def _untrusted_record(self, findings, removed, score, raw, source):
        """Persist what was found, if anything, on the tickets in self. Uses the helpdesk service
        account: staff can read the log, a portal customer cannot, and no sudo() is involved."""
        if not self or not (findings or removed or raw):
            return
        utils = self.env["zero_sudo.security.utils"]
        hd_env = utils._get_service_env("hams_helpdesk.user_helpdesk_service")
        Log = hd_env["hams_helpdesk.ticket.suspicion"]
        for ticket in self.with_env(hd_env):
            Log.create(
                {
                    "ticket_id": ticket.id,
                    "source": source,
                    "score": score,
                    "removed": removed,
                    "findings_json": ut.findings_to_json(findings),
                    "raw_original": json.dumps(raw, ensure_ascii=True)[: 2 * RAW_EVIDENCE_LIMIT] if raw else False,
                }
            )
            ticket_vals = {
                "suspicion_removed": ticket.suspicion_removed + removed,
                "suspicion_score": max(ticket.suspicion_score, score),
            }
            ticket_vals["suspicious"] = ticket_vals["suspicion_score"] >= ut.SUSPICION_THRESHOLD
            ticket.with_context(untrusted_filter_bypass=True).write(ticket_vals)

    # ---- the three entry points ----

    # [@ANCHOR: hams_helpdesk:untrusted_create]
    @api.model_create_multi
    def create(self, vals_list):
        filtered = []
        meta = []
        for vals in vals_list:
            new_vals, results, raw = self._untrusted_filter_vals(vals)
            findings, removed, score = self._untrusted_summary(results)
            if score >= ut.SUSPICION_THRESHOLD:
                new_vals["suspicious"] = True
            new_vals["suspicion_score"] = score
            new_vals["suspicion_removed"] = removed
            filtered.append(new_vals)
            meta.append((findings, removed, score, raw))
        records = super().create(filtered)
        for record, (findings, removed, score, raw) in zip(records, meta):
            record._untrusted_log_only(findings, removed, score, raw, "create")
        return records

    # [@ANCHOR: hams_helpdesk:untrusted_log_only]
    def _untrusted_log_only(self, findings, removed, score, raw, source):
        """Like _untrusted_record but the counters were already stored by create()."""
        if not (findings or removed or raw):
            return
        utils = self.env["zero_sudo.security.utils"]
        hd_env = utils._get_service_env("hams_helpdesk.user_helpdesk_service")
        hd_env["hams_helpdesk.ticket.suspicion"].create(
            {
                "ticket_id": self.id,
                "source": source,
                "score": score,
                "removed": removed,
                "findings_json": ut.findings_to_json(findings),
                "raw_original": json.dumps(raw, ensure_ascii=True)[: 2 * RAW_EVIDENCE_LIMIT] if raw else False,
            }
        )

    # [@ANCHOR: hams_helpdesk:untrusted_bypassed]
    def _untrusted_bypassed(self):
        """True when the context asks to skip the filter (the mixin's own bookkeeping and staff tools) and the caller may.
        The flag is a context key and a client can put any context key on a `call_kw` request, so it is ignored for a
        portal or public user: they are the strangers the filter exists for."""
        if not self.env.context.get("untrusted_filter_bypass"):
            return False
        user = self.env.user
        return not (user._is_public() or user.has_group("base.group_portal"))

    # [@ANCHOR: hams_helpdesk:untrusted_write]
    def write(self, vals):
        if self._untrusted_bypassed():
            return super().write(vals)
        specs = self._untrusted_field_specs()
        if not (set(vals) & set(specs)) and not (set(vals) & set(SUSPICION_FIELDS)):
            return super().write(vals)
        new_vals, results, raw = self._untrusted_filter_vals(vals)
        result = super().write(new_vals)
        if results:
            findings, removed, score = self._untrusted_summary(results)
            for ticket in self:
                ticket._untrusted_record(findings, removed, score, raw, "write")
        return result

    # [@ANCHOR: hams_helpdesk:untrusted_message_post]
    @public_rpc
    def message_post(self, **kwargs):
        # Not "if body": a message with only a subject is still text from outside.
        body = kwargs.get("body")
        results = []
        raw = {}
        if body and not self._untrusted_bypassed():
            text = str(body)
            result = ut.sanitize_any(text, MESSAGE_BODY_LIMIT, "message_body")
            if result.text != text:
                raw["message_body"] = text[:RAW_EVIDENCE_LIMIT]
            kwargs["body"] = Markup(result.text) if ut.looks_like_html(text) else result.text
            results.append(("message_body", result))
        for key, limit in (("subject", 300), ("email_from", 300), ("reply_to", 300)):
            if isinstance(kwargs.get(key), str) and kwargs[key]:
                head = ut.safe_header(kwargs[key], limit, key)
                if head.text != kwargs[key]:
                    raw[key] = kwargs[key][:1000]
                kwargs[key] = head.text
                results.append((key, head))
        # Attachment names are text from outside too (RTLO and hidden characters in a file name).
        # Attachment content is never read by an AI; the name is cleaned so staff and tools do not
        # render a disguised extension.
        if isinstance(kwargs.get("attachments"), (list, tuple)):
            cleaned = []
            for att in kwargs["attachments"]:
                if isinstance(att, (list, tuple)) and att and isinstance(att[0], str):
                    head = ut.safe_filename(att[0])
                    if head.text != att[0]:
                        raw.setdefault("attachment_names", []).append(att[0][:300])
                    results.append(("attachment_name", head))
                    att = (head.text or "attachment",) + tuple(att[1:])
                cleaned.append(att)
            kwargs["attachments"] = cleaned
        # What the inbound-mail inspection (mail_thread_untrusted.py) found about this very message:
        # header allow-list, text/plain against text/html, attachment names, archives.
        message_id = kwargs.get("message_id")
        parked = stash_for(self.env).pop(message_id, None) if message_id else None
        if parked and self._name == "hams_helpdesk.ticket" and len(self) == 1 and not parked.get("new_ticket"):
            held = self._inbound_reply_hold_reason(kwargs.get("email_from"), kwargs.get("author_id"), parked.get("mail_signals"))
            if held:
                kwargs.pop("subtype_id", None)
                kwargs.update(subtype_xmlid="mail.mt_note", author_id=False)
                kwargs["body"] = Markup("<p><strong>Held email reply</strong> (not posted in anyone's name): %s.</p>%s") % (held, Markup(kwargs.get("body") or ""))
        message = super().message_post(**kwargs)
        if (results or parked) and self:
            findings, removed, score = self._untrusted_summary(results)
            if parked:
                findings = (findings + parked["findings"])[: ut.MAX_FINDINGS]
                score = max(score, parked["score"])
                removed += parked["removed"]
            for ticket in self:
                ticket._untrusted_record(findings, removed, score, raw, "message")
        return message

    # [@ANCHOR: hams_helpdesk:inbound_reply_hold_reason]
    def _inbound_reply_hold_reason(self, email_from, author_id, signals):
        """Why an inbound email reply onto this ticket must land as an internal note not posted in the sender's name, or ''.
        Two reasons: the From line fails SES authentication (a spoofed From would post as the member or staff it names), or the
        sender is neither a participant of the ticket (its customer, a follower, or an address that wrote on it before) nor a
        user. The admin@/support@ alias accepts any sender, so a stranger who knew a Message-ID would otherwise post a customer-
        visible message that mails the customer."""
        reason = failed_sender_authentication(signals)
        if reason:
            return reason
        if author_id and self.env["hams_helpdesk.ticket"]._inbound_sender_is_member(author_id):
            return ""
        hd_env = self.env["zero_sudo.security.utils"]._get_service_env("hams_helpdesk.user_helpdesk_service")
        ticket = self.with_env(hd_env)
        known = (ticket.partner_id | ticket.message_partner_ids).mapped("email")
        # Not the held notes: a stranger's earlier reply landed as an internal note, and that must not vouch for their next one.
        known += [m.email_from for m in ticket.message_ids if m.message_type == "email" and not m.subtype_id.internal]
        wanted = parseaddr(email_from or "")[1].lower()
        if wanted and wanted in {parseaddr(k or "")[1].lower() for k in known if k}:
            return ""
        if author_id and author_id in (ticket.partner_id | ticket.message_partner_ids).ids:
            return ""
        return "the sender is not a participant of this ticket"

    # [@ANCHOR: hams_helpdesk:untrusted_attachment_count]
    def _untrusted_attachment_count(self):
        """How many attachments the ticket has, or None when the caller cannot count them. They are
        counted, never opened: no AI reader gets attachment content."""
        self.ensure_one()
        try:
            utils = self.env["zero_sudo.security.utils"]
            hd_env = utils._get_service_env("hams_helpdesk.user_helpdesk_service")
            return hd_env["ir.attachment"].search_count([("res_model", "=", self._name), ("res_id", "=", self.id)])
        except Exception as e:  # audit-ignore-catch-all: counting is advisory; the notice is stated either way
            _logger.info("Could not count attachments of ticket %s: %s", self.id, e)
            return None

    # ---- the safe view every AI reader uses ----

    # [@ANCHOR: hams_helpdesk:untrusted_safe_view]
    @api.private
    def safe_view(self, max_chars=0):
        """One dict per ticket with only filtered, visible text, the findings, and an untrusted
        wrapper. No AI reads a raw ticket body, raw HTML or raw metadata: use this."""
        views = []
        for ticket in self:
            subject = ut.scan_text(ticket.name or "", 300, "name")
            body = ut.sanitize_any(ticket.description or "", 20000, "description")
            call = ut.scan_text(ticket.callsign or "", 40, "callsign")
            results = [subject, body, call]
            findings, removed, score = ut.merge(results)
            findings.extend(ut.scan_concatenation([subject.plain, body.plain]))
            suspicious = bool(ticket.suspicious) or score >= ut.SUSPICION_THRESHOLD
            if ticket.suspicion_score or ticket.suspicion_removed:
                # What the filter found when the ticket arrived (the text is stored already clean).
                findings.append(
                    {"vector": "recorded_at_intake", "location": "ticket", "count": ticket.suspicion_removed, "excerpt": "", "weight": ticket.suspicion_score}
                )
            text = body.plain
            if max_chars and len(text) > max_chars:
                text = "%s... [truncated, %d chars total; read the ticket for the rest]" % (text[:max_chars], len(body.plain))
            attachment_count = ticket._untrusted_attachment_count()
            payload = "Subject: %s\nCallsign: %s\n\n%s" % (subject.text, call.text, text)
            views.append(
                {
                    "id": ticket.id,
                    "subject": subject.text,
                    "callsign": call.text,
                    "description": body.plain,
                    "untrusted_block": ut.wrap_untrusted(payload, "ticket"),
                    "attachments": attachment_count,
                    "attachments_notice": ut.attachment_notice(attachment_count) if attachment_count is not None else ut.ATTACHMENT_NOTICE_UNKNOWN,
                    "suspicious": suspicious,
                    "suspicion_score": max(score, ticket.suspicion_score or 0),
                    "removed_or_flagged": removed + len(findings),
                    "findings": [
                        # No excerpt: it holds the very text that was removed. Staff read it in the log.
                        {k: f[k] for k in ("vector", "location", "count")} for f in findings
                    ],
                }
            )
        return views


# [@ANCHOR: hams_helpdesk_untrusted_mixin_hams_helpdesk_ticket_suspicion]
class HamsHelpdeskTicketSuspicion(models.Model):
    _name = "hams_helpdesk.ticket.suspicion"
    _description = "What the untrusted-text filter removed or flagged on a ticket (staff evidence)"
    _order = "id desc"

    name = fields.Char(compute="_compute_name", store=True)
    ticket_id = fields.Many2one("hams_helpdesk.ticket", required=True, ondelete="cascade", index=True)
    source = fields.Char()
    score = fields.Integer()
    removed = fields.Integer()
    findings_json = fields.Text(help="List of {vector, location, count, excerpt, weight}; excerpts are escaped.")
    raw_original = fields.Text(help="The text exactly as received, kept for evidence. Staff only. Never given to an AI.")
    findings_summary = fields.Char(compute="_compute_findings_summary")

    # [@ANCHOR: hams_helpdesk:suspicion_name]
    # Verified by [@ANCHOR: hams_helpdesk:test_suspicion_record_name]
    @api.depends("ticket_id", "source")
    def _compute_name(self):
        # Never the removed text or the original: only where it came from and which ticket.
        for rec in self:
            rec.name = "%s (ticket %s)" % (rec.source or "text", rec.ticket_id.id)

    # [@ANCHOR: hams_helpdesk:suspicion_findings_summary]
    @api.depends("findings_json")
    def _compute_findings_summary(self):
        for rec in self:
            items = ut.findings_from_json(rec.findings_json)
            rec.findings_summary = "; ".join(
                "%s x%s in %s" % (f.get("vector"), f.get("count"), f.get("location")) for f in items
            )[:500]
