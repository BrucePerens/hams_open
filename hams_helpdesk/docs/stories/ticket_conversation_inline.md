# Story: Staff read every message in full, inline, on the ticket form [@ANCHOR: hams_helpdesk:COMM_story_ticket_conversation_inline]

As **the on-duty operator**, I want each message of a ticket shown whole and as readable HTML, so that I never meet raw markup or click
"show more" in the chatter just to read an email.

## The Process

1. The form has a Conversation tab `[@ANCHOR: hams_helpdesk:view_conversation_tab]` showing every email and note oldest first
   `[@ANCHOR: hams_helpdesk:ticket_conversation_field]` `[@ANCHOR: hams_helpdesk:compute_conversation_html]`, each body whole, rendered by the
   shared allow-list sanitiser `[@ANCHOR: hams_helpdesk:conversation_safe_body]`: nested tables, bold text and links stay; script, iframe,
   forms, styles, images and event handlers are gone; links are http, https or mailto only, open in a new tab with
   `rel="nofollow noopener noreferrer"`; no remote image is ever fetched. A phishing ticket's links are text.
2. Each message is one block `[@ANCHOR: hams_helpdesk:conversation_message_block]`: who, when, subject, body.
3. The chatter under the form is still there for replying; the tab is the place to read.

**Status:** Verified by `tests/test_ticket_conversation_inline.py`.
