# Story: External AI Triage Can Post an Internal Note [@ANCHOR: hams_helpdesk:COMM_story_ai_triage_internal_notes]

As the **external ticket-triage MCP (Model Context Protocol) server** (`daemons/hams_ticket_triage_mcp`, hams_com),
I want to post an admin-only internal note onto a ticket I'm scoped to read,
so that my analysis is visible to staff without ever being customer-visible, and without needing
write access to the ticket model at all.

## The Process

1. The MCP server's `post_internal_note` tool calls this method, which posts the note to the
   ticket's own chatter as an internal (`mail.mt_note`, never customer-visible) note. `mail.thread`'s
   default `_mail_post_access = 'write'` would otherwise require write access to the model, so this
   method elevates internally to `hams_helpdesk.user_helpdesk_service`, the same account
   `_automated_routing_and_notification()` and `action_portal_close()` already elevate to for their
   own `message_post()` calls `[@ANCHOR: hams_helpdesk:COMM_mcp_post_internal_note]`.
2. Which tickets the caller may touch at all is decided exactly once, before any elevation: a
   `self.read(["ticket_type"])` runs first, under the CALLING identity's own env, forcing the same
   `ir.rule` (`rule_helpdesk_ticket_ai_triage_external_allowlist`) and `ir.model.access` check that
   already govern which tickets `group_ai_triage_external_service` can list/read. If the ticket's
   `ticket_type` isn't on that rule's allow-list, this raises `AccessError` and nothing is posted --
   "which tickets external AI may touch" is defined in exactly one place (the `ir.rule` domain), not
   duplicated here `[@ANCHOR: hams_helpdesk:mcp_post_internal_note]`.

**Status:** Verified by
`test_05_mcp_post_internal_note_posts_as_internal_note_on_allowlisted_ticket` and
`test_06_mcp_post_internal_note_enforces_allowlist_before_elevating`
(tests/test_helpdesk_ai_triage_external.py).

## The triage agent moves clear spam to the spam stage

Bruce, 2026-10-26: "have it close spam tickets". Besides its one internal note, the triage agent can call `mark_spam`
on a ticket in the New stage that it was offered in the current run. The tool calls `mcp_mark_spam()` on the ticket
[@ANCHOR: hams_helpdesk:COMM_mcp_mark_spam], which re-reads the ticket under the agent's own allow-list before it
elevates [@ANCHOR: hams_helpdesk:mcp_mark_spam], moves it to the Spam / Phishing (Quarantined) stage and posts the agent's
reason, filtered like every note it writes, as an internal note. "Close" means this reversible quarantine stage: nothing is
deleted, staff move the ticket back to New to undo it, and the sender is never mailed (a move into the spam stage sends no
"your issue has been updated" message). A ticket a human has already picked up is refused. The move happens whatever
`hams_helpdesk.triage_quarantine_verdicts` says, because the tool is the explicit action (the judging body is
[@ANCHOR: hams_helpdesk:triage_judge]); only a verdict recorded on its own follows that setting.

**Status:** Verified by `test_07_mcp_mark_spam_moves_a_new_ticket_to_the_spam_stage_with_a_note`,
`test_08_mcp_mark_spam_refuses_a_ticket_a_human_already_picked_up` and
`test_09_mcp_mark_spam_enforces_allowlist_before_elevating` (tests/test_helpdesk_ai_triage_external.py).

## The triage agent also reads automatic server-exception tickets

Bruce, 2026-11-13: "For each ticket I expect to see its read on what is going on." The allow-list rule
(`rule_helpdesk_ticket_ai_triage_external_allowlist`) includes `server_exception`, the automatic exception, failed-unit
and pager-mirrored tickets, and a new one wakes the agent like any other. It sees them only through the same filtered
untrusted block, and may post its internal note; it cannot quarantine one (`mcp_mark_spam` refuses, `mcp_record_verdict`
records the verdict but leaves the ticket in New).

**Status:** Verified by `test_10_the_triage_agent_reads_and_notes_a_server_exception_ticket_but_cannot_quarantine_it`
(tests/test_helpdesk_ai_triage_external.py) and `test_01b_a_server_exception_ticket_wakes_the_triage_agent_too`
(tests/test_triage_wakeup.py).

## The triage agent sees whether a server exception has happened before

Tickets 170 and 201 (2026-12-01) were the same `SerializationFailure` in `website_visitor._upsert_visitor` on two routes, so
two fingerprints and two tickets; the agent saw only 201's single occurrence and called it a one-off. `mcp_related_exceptions()`
on a server-exception ticket returns every fingerprint with the same exception, innermost frame and module as the ticket's own
(the fingerprint without the route), oldest first, at most 20: the ticket id, its stage, the source, the occurrence count and the
first and last time seen, and which row is this ticket. Nothing else: no route, frame or trace text, so no browser- or
relay-supplied string reaches the model unfiltered by this path. The ticket is read under the caller's own allow-list first and
only the triage account, helpdesk staff and the superuser may call it; the fingerprints are then read as the helpdesk service
account, since the triage account has no access to that model [@ANCHOR: hams_helpdesk:mcp_related_exceptions].

**Status:** Verified by `test_same_exception_and_frame_on_another_route_is_listed_with_counts`
(tests/test_triage_related_exceptions.py).
