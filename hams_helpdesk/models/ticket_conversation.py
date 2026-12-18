# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""The ticket's text as staff read it: every message body inline on the form.

The Odoo chatter shows an email message in a shadow DOM and folds parts of it behind a button, so a long table-nested marketing
mail needs clicks before it can be read. Everything here renders from the shared allow-list sanitiser (untrusted_text.sanitize_html:
no script, iframe, form, style, image or event handler; only http, https and mailto links), so what is produced is plain,
fully visible, inert HTML. Links open in a new tab with rel nofollow noopener noreferrer; no remote image is ever loaded.
Full description: docs/stories/ticket_conversation_inline.md.
"""

import re

from markupsafe import Markup, escape

from . import untrusted_text as ut

BODY_LIMIT = 50000
_LINK = re.compile(r'(<a href="[^"]*" rel="nofollow noopener noreferrer")>')


# [@ANCHOR: hams_helpdesk:conversation_safe_body]
def safe_body(body):
    """``body`` (HTML or plain text, trusted or not) as sanitised HTML Markup, every link with target _blank. Empty for no text."""
    text = str(body or "")
    if not text.strip():
        return Markup("")
    if ut.looks_like_html(text):
        clean = ut.sanitize_html(text, BODY_LIMIT, "message_body").text
    else:
        clean = "<p>%s</p>" % str(escape(ut.scan_text(text, BODY_LIMIT, "message_body").text)).replace("\n", "<br>")
    return Markup(_LINK.sub(r'\1 target="_blank">', clean))


# [@ANCHOR: hams_helpdesk:conversation_message_block]
def message_block(who, when, subject, body, internal=False):
    """One message as a visible block: a heading line (who, when, internal note), the subject if any, then the whole body."""
    heading = Markup("<strong>%s</strong> <span>%s</span>%s") % (
        who or "",
        when or "",
        Markup(" <em>(internal note)</em>") if internal else Markup(""),
    )
    subject_line = Markup("<div>Subject: %s</div>") % subject if subject else Markup("")
    return Markup(
        '<div class="o_helpdesk_message" style="border-top:1px solid #ccc;margin-top:12px;padding-top:8px">'
        "<div>%s</div>%s<div>%s</div></div>"
    ) % (heading, subject_line, safe_body(body))
