# Story: The emails about a ticket carry its text [@ANCHOR: hams_helpdesk:COMM_story_ticket_email_full_text]

As **the on-duty operator**, I want the email that tells me about a ticket to contain what the ticket says, so that I do not have to open
the link to learn what it is about.

## The Process

1. An inbound email makes a ticket and its whole text becomes the ticket's problem text `[@ANCHOR: hams_helpdesk:message_new_description]`
   (the assignment email is composed before the first message is posted, so it needs the text at creation).
2. The assignment email (also the one sent when a held ticket is released) has the problem text, the "assigned to you" line, then the Subject
   and From lines `[@ANCHOR: hams_helpdesk:assignment_notice_body]` `[@ANCHOR: hams_helpdesk:ticket_text_for_email]`
   `[@ANCHOR: hams_helpdesk:ticket_requester_text]`, then the mail layout's link to the ticket. The shift CC and the shift handoff email carry the
   same block. The text is the sanitised HTML the ticket already stores; a phishing ticket's links are text.
3. Emails to the customer (status updates) are unchanged. The urgent child-safety notice stays without ticket text on purpose.
   A staff email about a reply or note on a ticket is Odoo's own message email and already holds the whole message body.

**Status:** Verified by `tests/test_ticket_email_full_text.py`.
