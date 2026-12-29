# Reading the original email

A helpdesk agent looking at a suspicious ticket presses **View source** on the ticket form
[@ANCHOR: hams_helpdesk:view_source_button] [@ANCHOR: hams_helpdesk:action_view_source] and sees the email that opened the
ticket, headers and all, in a new tab.

The mail often carries phishing links, so the page is plain text only [@ANCHOR: hams_helpdesk:email_source_route]:
`text/plain`, `nosniff`, a sandboxing content security policy, nothing rendered and nothing clickable. Only helpdesk
agents, managers and system administrators may open it; anyone else gets 404.

The mail is stored when it is ingested, cut at 2 MB [@ANCHOR: hams_helpdesk:raw_email_capped], and kept as long as the
ticket. Only the mail that opened a ticket is kept, not later replies. For a ticket made before this, an administrator
feeds the archived mail (the `processed/` prefix of the inbound bucket) to `_attach_raw_email` in an odoo shell, which
matches it by Message-ID [@ANCHOR: hams_helpdesk:attach_raw_email].
