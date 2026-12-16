# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
# -*- coding: utf-8 -*-
"""Staff read every message of a ticket whole, inline, as sanitised HTML (the form's Conversation tab)."""
from markupsafe import Markup

from odoo.tests.common import tagged
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase

from ..models.ticket_conversation import message_block, safe_body

LINK = "http://url.example.com/ls/click?upn=abc-2Fdef"
MARKETING = (
    "<table><tr><td><table><tr><td><table><tbody><tr><td> Dear Exhibitors, <br>"
    "We offer hotels for <strong>WHX Miami 2027</strong>, June 17 - 19. "
    '<a href="%s"><strong>Book Now</strong></a><br><strong>Kind regards,</strong><br>'
    "</td></tr></tbody></table></td></tr></table></td></tr></table>" % LINK
)
HOSTILE = (
    '<p>Hello</p><script>alert(1)</script><img src="http://track.example/p.gif" onerror="alert(2)">'
    '<a href="javascript:alert(3)" onclick="alert(4)">click</a><iframe src="http://evil.example"></iframe>'
    '<form action="http://evil.example"><input name="x"></form><p onmouseover="alert(5)">tail</p>'
)


@tagged("post_install", "-at_install", "standard")
class TestTicketTextInline(HamsTransactionCase):
    def _ticket(self, **vals):
        vals.setdefault("name", "WHX Miami 2027")
        return self.env["hams_helpdesk.ticket"].create(vals)

    def test_01_marketing_mail_stays_whole_html(self):
        # Tests [@ANCHOR: hams_helpdesk:conversation_safe_body]
        html = str(safe_body(MARKETING))
        self.assertIn("<table>", html)
        self.assertIn("<strong>WHX Miami 2027</strong>", html)
        self.assertIn("Kind regards", html)
        self.assertIn('href="%s"' % LINK, html)
        self.assertIn('rel="nofollow noopener noreferrer" target="_blank"', html)
        self.assertNotIn("&lt;", html, "markup must not be shown as escaped text")

    def test_02_hostile_mail_is_inert(self):
        # Tests [@ANCHOR: hams_helpdesk:conversation_safe_body]
        html = str(safe_body(HOSTILE)).lower()
        for needle in ("<script", "<img", "<iframe", "<form", "<input", "onerror", "onclick", "onmouseover", "javascript:", "alert("):
            self.assertNotIn(needle, html)
        self.assertIn("hello", html)
        self.assertIn("tail", html)

    def test_03_plain_text_is_escaped(self):
        # Tests [@ANCHOR: hams_helpdesk:conversation_safe_body]
        self.assertEqual(str(safe_body("a < b\nsecond")), "<p>a &lt; b<br>second</p>")
        self.assertEqual(str(safe_body("")), "")

    def test_04_blocks(self):
        # Tests [@ANCHOR: hams_helpdesk:conversation_message_block]
        block = str(message_block("Ann <x>", "2026-12-15", "Hi", "<p>body</p>", internal=True))
        self.assertIn("Ann &lt;x&gt;", block)
        self.assertIn("(internal note)", block)
        self.assertIn("<p>body</p>", block)

    def test_05_conversation_tab_shows_every_body(self):
        # Tests [@ANCHOR: hams_helpdesk:compute_conversation_html]
        # Tests [@ANCHOR: hams_helpdesk:ticket_conversation_field]
        ticket = self._ticket()
        ticket.message_post(body=Markup(MARKETING), message_type="comment", subtype_xmlid="mail.mt_comment")
        ticket.message_post(body=Markup(HOSTILE), message_type="comment", subtype_xmlid="mail.mt_note")
        html = str(ticket.conversation_html)
        self.assertIn("Kind regards", html)
        self.assertIn("<table>", html)
        self.assertIn("(internal note)", html)
        self.assertIn("tail", html)
        for needle in ("<script", "onerror", "javascript:", "<iframe", "<form"):
            self.assertNotIn(needle, html.lower())

    def test_06_form_has_the_conversation_tab(self):
        # Tests [@ANCHOR: hams_helpdesk:view_conversation_tab]
        arch = self.env["hams_helpdesk.ticket"].get_view(self.env.ref("hams_helpdesk.view_hams_helpdesk_ticket_form").id)["arch"]
        self.assertIn('name="conversation_html"', arch)
