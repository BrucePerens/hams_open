# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
"""Real, testable coverage for hams_helpdesk/models/inbound_spam_filter.py --
built directly from real spam/phishing tickets so this proves the actual reported patterns are
caught, not synthetic lookalikes, alongside clearly-legitimate fixtures
proving the heuristic does not flag ordinary support requests."""
from odoo.tests.common import tagged
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase

import time
from email import message_from_bytes

from odoo.addons.hams_helpdesk.models.inbound_spam_filter import (
    BULK_SCORE_THRESHOLD,
    SPAM_SUBJECT_PATTERNS,
    STORED_TICKET_SCORE_THRESHOLD,
    _brand_mentioned,
    _domain_matches_brand,
    _extract_link_domains,
    _registrable_domain,
    bulk_allowlisted,
    bulk_mail_findings,
    detect_bulk_mail_signals,
    detect_inbound_spam_signals,
    html_shape,
    _SIZE_ATTR_RE,
    inbound_spam_reasons,
    mail_signals,
    own_authenticated_sender,
    ses_verdict_reasons,
    ses_verdicts,
)
from .bulk_mail_fixtures import (
    BULK_HEADERS,
    REAL_LEGITIMATE_NAMES,
    REAL_MISSED_SPAM_NAMES,
    SES_PASS_HEADERS,
    newsletter_body,
    raw_message,
)


@tagged("post_install", "-at_install", "standard")
class TestInboundSpamFilter(HamsTransactionCase):
    # ------------------------------------------------------------------
    # Real spam/phishing fixtures (tickets #4/#5/#7, #13, #15 from the
    # the table of real tickets).
    # ------------------------------------------------------------------

    def test_01_domain_expiring_spam_is_flagged(self):
        # Tests [@ANCHOR: hams_helpdesk:inbound_detect_spam_signals]
        reasons = detect_inbound_spam_signals(
            subject="You have domain(s) expiring soon",
            body_html="<p>Act now to renew your domain(s) before they expire.</p>",
        )
        self.assertTrue(reasons, "Near-duplicate domain-expiry spam must be flagged.")
        self.assertTrue(
            any("domain-renewal" in reason for reason in reasons),
            reasons,
        )

    def test_02_nda_secure_document_phishing_lure_is_flagged(self):
        # Ticket #15: "Non Disclosure Agreement. Secure document" --
        # ShareFile-impersonation credential-harvesting lure per the
        # answered question's own write-up.
        body = (
            '<p>Please review and sign this Non Disclosure Agreement via '
            'our ShareFile secure document portal.</p>'
            '<p><a href="https://sharefile-secure-login.example.net/sign">'
            'Open in ShareFile</a></p>'
        )
        reasons = detect_inbound_spam_signals(
            subject="Non Disclosure Agreement. Secure document for your review",
            body_html=body,
        )
        self.assertTrue(reasons, "The NDA/secure-document phishing lure must be flagged.")
        self.assertTrue(
            any("NDA" in reason for reason in reasons),
            reasons,
        )
        self.assertTrue(
            any("sharefile" in reason.lower() for reason in reasons),
            reasons,
        )

    def test_03_quickbooks_redirect_phishing_is_flagged(self):
        # Ticket #13: a QuickBooks-impersonation "negative review" scare
        # email whose actual link goes through a redirect tracker to a
        # non-Intuit domain -- the exact click.sleadtrack.com -> non-Intuit
        # redirect seen in the real ticket.
        body = (
            "<p>A customer has provided negative feedback about your "
            "QuickBooks account. "
            '<a href="https://click.sleadtrack.com/go?id=1">'
            "Click here to respond via QuickBooks Online</a></p>"
        )
        reasons = detect_inbound_spam_signals(
            subject="A customer has provided negative feedback on your QuickBooks listing",
            body_html=body,
        )
        self.assertTrue(reasons, "The QuickBooks redirect phishing email must be flagged.")
        self.assertTrue(
            any("quickbooks" in reason.lower() for reason in reasons),
            reasons,
        )

    def test_04_rfq_and_leadgen_commercial_spam_is_flagged(self):
        reasons = detect_inbound_spam_signals(
            subject="High-Potential RFQs in Computer Hardware & Electronics",
            body_html="<p>We found high-intent buyer leads matching your profile.</p>",
        )
        self.assertTrue(reasons)

    def test_05_app_conversion_marketing_spam_is_flagged(self):
        reasons = detect_inbound_spam_signals(
            subject="Turn your online store into an iOS & Android app",
            body_html="<p>Launch your own mobile app today.</p>",
        )
        self.assertTrue(reasons)

    def test_06_pending_violation_reports_scare_spam_is_flagged(self):
        reasons = detect_inbound_spam_signals(
            subject="Action Required: 5 Pending Violation Reports",
            body_html="<p>Your account has pending violations. Act now.</p>",
        )
        self.assertTrue(reasons)

    # ------------------------------------------------------------------
    # Legitimate-ticket fixtures: a genuine human inquiry must NEVER be
    # flagged -- this is the false-positive-risk coverage the
    # design requires explicitly.
    # ------------------------------------------------------------------

    def test_07_genuine_membership_question_is_not_flagged(self):
        reasons = detect_inbound_spam_signals(
            subject="General question about membership",
            body_html="<p>Hi, I'm trying to renew my membership and the portal "
            "gave me an error. Can someone help?</p>",
        )
        self.assertEqual(reasons, [])

    def test_08_genuine_delivery_problem_report_is_not_flagged(self):
        reasons = detect_inbound_spam_signals(
            subject="Delivery problem report",
            body_html="<p>Mail to postmaster bounced for one of our list "
            "members, here is the bounce report.</p>",
        )
        self.assertEqual(reasons, [])

    def test_09_genuine_mention_of_a_brand_without_a_link_is_not_flagged(self):
        # A real customer mentioning a brand name in plain conversation
        # (no call-to-action link) must not be treated as impersonation --
        # see inbound_spam_filter.py's own "gated on an actual link"
        # rationale.
        reasons = detect_inbound_spam_signals(
            subject="Question about my FedEx package and PayPal receipt",
            body_html="<p>I paid via PayPal and my FedEx package never arrived, "
            "can you help me look into it?</p>",
        )
        self.assertEqual(reasons, [])

    def test_10_legitimate_brand_link_matching_its_own_domain_is_not_flagged(self):
        # A link that genuinely points at the brand's own real domain must
        # not be flagged as impersonation just because the brand is named,
        # regardless of who the message is actually from (a real colleague
        # sharing a real envelope, not DocuSign itself).
        reasons = detect_inbound_spam_signals(
            subject="Our DocuSign envelope for the sponsorship agreement",
            body_html='<p>Please sign via DocuSign: '
            '<a href="https://www.docusign.net/Signing/envelope123">Sign now</a></p>',
        )
        self.assertEqual(reasons, [])

    # ------------------------------------------------------------------
    # Hostile and edge-case input (the function's docstring promises it
    # never raises on malformed input, and it runs inside mail ingestion).
    # ------------------------------------------------------------------

    def test_11_malformed_href_does_not_raise_and_other_links_still_count(self):
        # urlsplit("http://[x/") raises ValueError("Invalid IPv6 URL"); one such href used to break the whole
        # function. The well-formed link in the same message must still be judged.
        body = (
            '<p>Your QuickBooks account: <a href="http://[x/">one</a> '
            '<a href="https://click.sleadtrack.com/go?id=1">two</a></p>'
        )
        reasons = detect_inbound_spam_signals(subject="Account notice", body_html=body)
        self.assertTrue(any("quickbooks" in reason.lower() for reason in reasons), reasons)

    def test_12_only_malformed_hrefs_flag_nothing(self):
        body = '<p>See <a href="http://[x/">this</a> and <a href="https://[::1/">that</a></p>'
        self.assertEqual(detect_inbound_spam_signals(subject="Hello", body_html=body), [])

    def test_13_none_subject_and_body_are_accepted(self):
        self.assertEqual(detect_inbound_spam_signals(subject=None, body_html=None), [])

    def test_14_unsuccessful_payment_lure_is_flagged(self):
        reasons = detect_inbound_spam_signals(
            subject="Unsuccessful payment for your subscription", body_html="<p>Update your card.</p>"
        )
        self.assertTrue(any("billing" in reason for reason in reasons), reasons)

    def test_15_lookalike_domains_are_not_the_brands_own_domain(self):
        # "evilintuit.com" ends with "intuit.com" as a string but is not a subdomain of it, and
        # "intuit.com.evil.example" merely starts with it. Both must be flagged as impersonation.
        for link in ("https://evilintuit.com/login", "https://intuit.com.evil.example/login"):
            reasons = detect_inbound_spam_signals(
                subject="Your QuickBooks invoice",
                body_html='<p>Pay in QuickBooks: <a href="%s">open</a></p>' % link,
            )
            self.assertTrue(any("quickbooks" in reason.lower() for reason in reasons), (link, reasons))

    def test_16_brand_subdomain_and_uppercase_host_match_the_real_domain(self):
        reasons = detect_inbound_spam_signals(
            subject="Your QuickBooks invoice",
            body_html='<p>Pay in QuickBooks: <a href="https://Accounts.INTUIT.com/pay">open</a></p>',
        )
        self.assertEqual(reasons, [])

    def test_16b_the_link_and_brand_helpers_by_themselves(self):
        # Tests [@ANCHOR: hams_helpdesk:inbound_registrable_domain]
        # Tests [@ANCHOR: hams_helpdesk:inbound_domain_matches_brand]
        # Tests [@ANCHOR: hams_helpdesk:inbound_extract_link_domains]
        # Tests [@ANCHOR: hams_helpdesk:inbound_brand_mentioned]
        self.assertEqual(_registrable_domain("WWW.Intuit.com "), "intuit.com")
        self.assertEqual(_registrable_domain("accounts.intuit.com"), "accounts.intuit.com")  # only a leading www. goes
        self.assertEqual(_registrable_domain(""), "")
        self.assertEqual(_registrable_domain(None), "")
        self.assertTrue(_domain_matches_brand("intuit.com", ("intuit.com",)))
        self.assertTrue(_domain_matches_brand("www.intuit.com", ("intuit.com",)))
        self.assertTrue(_domain_matches_brand("accounts.intuit.com", ("intuit.com",)))
        self.assertFalse(_domain_matches_brand("notintuit.com", ("intuit.com",)))
        self.assertFalse(_domain_matches_brand("intuit.com.evil.example", ("intuit.com",)))
        self.assertFalse(_domain_matches_brand("", ("intuit.com",)))
        body = '<a href="https://Click.Example.org/x">a</a> <a href=\'http://www.intuit.com/\'>b</a> <a href="http://[x/">bad</a> <a href="/relative">c</a>'
        self.assertEqual(_extract_link_domains(body), {"click.example.org", "www.intuit.com"})
        self.assertEqual(_extract_link_domains(None), set())
        self.assertTrue(_brand_mentioned("paypal", "Your PayPal account"))
        self.assertFalse(_brand_mentioned("paypal", "paypalish and unpaypal"))
        self.assertFalse(_brand_mentioned("dhl", ""))

    # ------------------------------------------------------------------
    # Amazon SES scan verdicts [@ANCHOR: test_ses_verdicts_flag_only_a_fail]
    # ------------------------------------------------------------------

    def _ses_message(self, spam, virus):
        raw = ("X-SES-Spam-Verdict: %s\r\nX-SES-Virus-Verdict: %s\r\nSubject: hi\r\n\r\nbody\r\n" % (spam, virus)).encode()
        return message_from_bytes(raw)

    def test_17_ses_verdicts_flag_only_a_fail(self):
        # Tests [@ANCHOR: hams_helpdesk:ses_verdicts]
        # Tests [@ANCHOR: hams_helpdesk:inbound_ses_verdict_reasons]
        self.assertEqual(ses_verdict_reasons(ses_verdicts(self._ses_message("PASS", "PASS"))), [])
        self.assertEqual(ses_verdict_reasons(ses_verdicts(self._ses_message("GRAY", "PROCESSING_FAILED"))), [])
        spam = ses_verdict_reasons(ses_verdicts(self._ses_message("FAIL", "PASS")))
        self.assertEqual(len(spam), 1)
        self.assertIn("spam scan verdict: FAIL", spam[0])
        both = ses_verdict_reasons(ses_verdicts(self._ses_message("fail", "FAIL")))
        self.assertEqual(len(both), 2)

    def test_18_a_message_without_ses_headers_has_no_verdicts(self):
        # Tests [@ANCHOR: hams_helpdesk:ses_verdicts]
        # Tests [@ANCHOR: hams_helpdesk:inbound_ses_verdict_reasons]
        message = message_from_bytes(b"Subject: hi\r\n\r\nbody\r\n")
        self.assertEqual(ses_verdicts(message), {})
        self.assertEqual(ses_verdict_reasons(ses_verdicts(message)), [])
        self.assertEqual(ses_verdict_reasons(None), [])

    def test_19_a_hostile_verdict_value_is_bounded(self):
        # Tests [@ANCHOR: hams_helpdesk:ses_verdicts]
        verdicts = ses_verdicts(self._ses_message("FAIL" + "x" * 500, "PASS"))
        self.assertLessEqual(len(verdicts["spam"]), 32)
        self.assertEqual(ses_verdict_reasons(verdicts), [])


@tagged("post_install", "-at_install", "standard")
class TestBulkMailSignals(HamsTransactionCase):
    """The weighted bulk/marketing rules and the single entry point inbound_spam_reasons(), against the real ticket
    names of hams_prod (ids 113-140) and synthetic legitimate mail. False positives are the named risk."""
    # Tests [@ANCHOR: hams_helpdesk:inbound_spam_reasons]

    def _signals(self, subject, headers=SES_PASS_HEADERS + BULK_HEADERS, **kw):
        return mail_signals(message_from_bytes(raw_message("info@hams.com", subject, headers=headers, **kw)))

    def test_20_the_real_missed_newsletters_are_flagged_with_their_headers(self):
        for subject in REAL_MISSED_SPAM_NAMES:
            reasons = inbound_spam_reasons(subject, newsletter_body(), self._signals(subject), {"spam": "PASS", "virus": "PASS"})
            self.assertTrue(reasons, subject)
            self.assertIn("bulk/marketing mail", reasons[0], subject)
            self.assertTrue(any("List-Unsubscribe" in r for r in reasons), reasons)

    def test_21_the_real_missed_newsletters_are_flagged_from_the_stored_ticket_alone(self):
        # Tests [@ANCHOR: hams_helpdesk:inbound_detect_bulk_mail_signals]
        # The retroactive pass has the subject and the sanitised body only (no headers, no plain part).
        body = "<table><table><table><table><p>text</p></table></table></table></table><a>Unsubscribe</a>"
        for subject in REAL_MISSED_SPAM_NAMES:
            self.assertFalse(detect_bulk_mail_signals(subject, body), "the live threshold needs the headers: %s" % subject)
            self.assertTrue(detect_bulk_mail_signals(subject, body, threshold=STORED_TICKET_SCORE_THRESHOLD), subject)

    def test_22_real_legitimate_names_with_an_ordinary_body_are_never_flagged(self):
        plain = "<p>Feed has not updated for 31 minutes.</p>"
        for name in REAL_LEGITIMATE_NAMES:
            self.assertEqual(inbound_spam_reasons(name, plain, {}, {"spam": "PASS", "virus": "PASS"}), [], name)
            self.assertEqual(inbound_spam_reasons(name, plain, self._signals(name, headers=SES_PASS_HEADERS, html=False, body="Hello")), [], name)

    def test_23_a_clickbait_subject_alone_is_not_enough(self):
        for subject in REAL_MISSED_SPAM_NAMES:
            self.assertEqual(inbound_spam_reasons(subject, "<p>A short plain note from a person.</p>", {}), [], subject)
            self.assertEqual(
                detect_bulk_mail_signals(subject, "<p>Short.</p>", {"list_id": True}), [], "one header plus a subject stays below the threshold"
            )

    def test_24_a_vendor_notice_with_an_unsubscribe_link_is_not_flagged(self):
        body = "<table><tr><td><p>Your domain hams.com renews on 1 Dec.</p></td></tr></table><p><a>Unsubscribe</a></p>"
        signals = {"list_unsubscribe": True, "has_plain": True, "plain_chars": 400, "html_chars": 900, "tables": 1, "table_depth": 1}
        self.assertEqual(inbound_spam_reasons("Renewal notice", body, signals), [])

    def test_25_each_weak_signal_has_its_own_reason_and_weight(self):
        # Tests [@ANCHOR: hams_helpdesk:inbound_bulk_mail_findings]
        findings = bulk_mail_findings(
            REAL_MISSED_SPAM_NAMES[0],
            newsletter_body(),
            self._signals("x", headers=BULK_HEADERS + "Auto-Submitted: auto-generated\r\nList-Id: <l.example.net>\r\n"),
        )
        reasons = [reason for _weight, reason in findings]
        for expected in (
            "List-Unsubscribe", "Precedence: bulk", "List-Id", "Auto-Submitted: auto-generated", "no plain-text alternative",
            "tables nested", "images", "tracking image", "view in browser", "update your preferences", "clickbait",
        ):
            self.assertTrue(any(expected.lower() in reason.lower() for reason in reasons), (expected, reasons))
        self.assertTrue(all(0 < weight <= 2 for weight, _reason in findings))
        self.assertGreaterEqual(BULK_SCORE_THRESHOLD, 3, "no two weak signals may flag a message")

    # Tests [@ANCHOR: hams_helpdesk_untrusted_text_result]
    def test_26_a_failed_dmarc_spf_dkim_adds_weight_only(self):
        # Tests [@ANCHOR: hams_helpdesk:inbound_mail_signals]
        failing = "Authentication-Results: amazonses.com; spf=fail smtp.mailfrom=x.example.net; dkim=fail header.i=@x.example.net; dmarc=fail header.from=x.example.net\r\n"
        signals = self._signals("Hello", headers=failing, html=False, body="Plain words from someone.")
        self.assertEqual((signals["spf"], signals["dkim"], signals["dmarc"]), ("fail", "fail", "fail"))
        self.assertEqual(inbound_spam_reasons("Hello", "<p>Plain words from someone.</p>", signals), [], "4 points of failures alone stay below 5")
        self.assertTrue(inbound_spam_reasons("Hello", "<p>Unsubscribe here</p>", signals))

    def test_27_only_the_ses_authentication_results_header_is_believed(self):
        forged = "Authentication-Results: mx.attacker.example; spf=pass; dkim=pass; dmarc=pass\r\n"
        signals = self._signals("Hello", headers=forged + SES_PASS_HEADERS.replace("pass", "fail"))
        self.assertEqual(signals["dmarc"], "fail", "the first header not written by amazonses.com is ignored")
        signals = self._signals("Hello", headers=forged)
        self.assertNotIn("dmarc", signals)

    def test_27b_a_forged_amazonses_copy_below_ses_own_header_is_ignored(self):
        # Tests [@ANCHOR: hams_helpdesk:inbound_mail_signals]
        # The sender can write a header naming amazonses.com too; it loses only because SES writes its own ABOVE the
        # sender's (the first amazonses.com header wins).
        forged = "Authentication-Results: amazonses.com; spf=pass; dkim=pass; dmarc=pass\r\n"
        signals = self._signals("Hello", headers=SES_PASS_HEADERS.replace("pass", "fail") + forged)
        self.assertEqual((signals["spf"], signals["dkim"], signals["dmarc"]), ("fail", "fail", "fail"))

    def test_28_members_and_our_own_authenticated_senders_are_exempt(self):
        # Tests [@ANCHOR: hams_helpdesk:inbound_own_authenticated_sender]
        subject = REAL_MISSED_SPAM_NAMES[0]
        signals = self._signals(subject)
        self.assertTrue(inbound_spam_reasons(subject, newsletter_body(), signals))
        self.assertEqual(inbound_spam_reasons(subject, newsletter_body(), signals, trusted_sender=True), [])
        self.assertTrue(
            inbound_spam_reasons(subject, newsletter_body(), dict(signals, dmarc="fail"), trusted_sender=True),
            "a spoofed member address (DMARC fail) does not bypass the filter",
        )
        own = dict(signals, from_domain="hams.com", dkim="pass")
        self.assertTrue(own_authenticated_sender(own))
        self.assertEqual(inbound_spam_reasons(subject, newsletter_body(), own), [])
        forged = dict(signals, from_domain="hams.com", dkim="fail", dmarc="fail")
        self.assertFalse(own_authenticated_sender(forged))
        self.assertTrue(inbound_spam_reasons(subject, newsletter_body(), forged), "a forged From: hams.com is judged")
        self.assertFalse(own_authenticated_sender(dict(signals, from_domain="evil-hams.com", dkim="pass")))

    def test_28b_github_notification_to_psl_is_not_scored_as_bulk(self):
        # Tests [@ANCHOR: hams_helpdesk:inbound_bulk_allowlisted]
        subject = REAL_MISSED_SPAM_NAMES[0]

        def judged(to_addr="psl@hams.com", from_addr="notifications@github.com", headers=SES_PASS_HEADERS + BULK_HEADERS):
            message = message_from_bytes(raw_message(to_addr, subject, from_addr=from_addr, headers=headers))
            signals = mail_signals(message)
            return signals, inbound_spam_reasons(subject, newsletter_body(), signals)

        signals, reasons = judged()
        self.assertTrue(signals["list_unsubscribe"])
        self.assertTrue(bulk_allowlisted(signals))
        self.assertEqual(reasons, [])
        for label, kwargs in (
            ("other sender", {"from_addr": "news@mailer.example.net"}),
            ("other alias", {"to_addr": "support@hams.com"}),
            ("no SES pass (forged sender)", {"headers": BULK_HEADERS}),
        ):
            signals, reasons = judged(**kwargs)
            self.assertFalse(bulk_allowlisted(signals), label)
            self.assertTrue(reasons, label)

    def test_29_the_new_lure_subjects_and_ses_fail_are_strong_signals(self):
        for subject in ("Your subscription renews soon", "Security alert for someone@gmail.com", "Trade receivable balance confirmation regarding the audit of K"):
            self.assertTrue(inbound_spam_reasons(subject, "<p>x</p>", {}), subject)
        self.assertTrue(inbound_spam_reasons("Question", "<p>x</p>", {}, {"spam": "FAIL"}))

    def test_29b_no_subject_pattern_has_an_unbounded_wildcard(self):
        # Tests [@ANCHOR: hams_helpdesk:inbound_detect_spam_signals]
        # Structural, not timed: an unbounded ".*" re-scans the rest of the subject at every start, quadratic on a long hostile one.
        for regex, _reason in SPAM_SUBJECT_PATTERNS:
            self.assertNotIn(".*", regex.pattern)
            self.assertNotIn(".+", regex.pattern)
        self.assertTrue(inbound_spam_reasons("Balance confirmation for the audit of K", "<p>x</p>", {}))
        self.assertFalse(
            [r for rx, r in SPAM_SUBJECT_PATTERNS if rx.search("balance confirmation" + " x" * 300 + " audit")]
        )

    # Tests [@ANCHOR: hams_helpdesk_mail_thread_untrusted_mail_thread]
    def test_28b_reply_headers_never_exempt_bulk_mail(self):
        # Tests [@ANCHOR: hams_helpdesk:inbound_mail_signals]
        subject = REAL_MISSED_SPAM_NAMES[0]
        # The sender already received this Message-ID (mail we sent, stored on a ticket) and quotes it back.
        ticket = self.env["hams_helpdesk.ticket"].create({"name": "Earlier thread", "description": "<p>x</p>"})
        ticket.message_post(body="<p>our earlier reply</p>", message_id="<known-reply@hams.com>")
        quoted = "In-Reply-To: <known-reply@hams.com>\r\nReferences: <known-reply@hams.com>\r\n"
        message = message_from_bytes(raw_message("info@hams.com", subject, headers=SES_PASS_HEADERS + BULK_HEADERS + quoted))
        signals = mail_signals(message)
        self.assertNotIn("reply_headers", signals)
        self.assertTrue(inbound_spam_reasons(subject, newsletter_body(), signals), "a quoted Message-ID does not exempt")
        self.assertTrue(inbound_spam_reasons(subject, newsletter_body(), dict(signals, reply_headers=True)), "nor does a claimed reply")

    def test_28c_genuine_member_replies_to_a_helpdesk_notification_are_not_flagged(self):
        # Tests [@ANCHOR: hams_helpdesk:inbound_spam_reasons]
        # With no reply exemption, a normal reply must still pass: the bulk rules need several weak signals together.
        quoted = (
            '<div class="gmail_quote"><blockquote style="margin:0 0 0 .8ex">'
            "<p>Hello, your ticket #123 has a new reply.</p>"
            '<p><a href="https://hams.com/helpdesk/123">View ticket</a></p><p>Powered by Odoo</p>'
            "</blockquote></div>"
        )
        body = "<div>Thanks, that fixed it. 73, W1AW</div><br>" + quoted
        reply_headers = (
            "In-Reply-To: <notification-123@hams.com>\r\nReferences: <notification-123@hams.com>\r\n"
            "X-Mailer: Apple Mail (2.3774.300.61.1.2)\r\n"
        )
        cases = {
            "Gmail, HTML only": SES_PASS_HEADERS + reply_headers,
            # Outlook / forwarding hosts often send with a Return-Path on another domain (one weak signal).
            "Outlook, Return-Path not aligned": SES_PASS_HEADERS + reply_headers + "Return-Path: <bounce@outlook.example.org>\r\n",
            # A vacation auto-reply is machine-generated and carries Precedence: bulk (a person's out-of-office).
            "out-of-office auto-reply": SES_PASS_HEADERS + reply_headers + "Auto-Submitted: auto-replied\r\nPrecedence: bulk\r\n",
        }
        for label, headers in cases.items():
            subject = "Re: [Ticket #123] Rotator not responding"
            signals = mail_signals(
                message_from_bytes(raw_message("info@hams.com", subject, from_addr="w1aw@member.example.com", body=body, headers=headers))
            )
            self.assertEqual(
                inbound_spam_reasons(subject, body, signals, {"spam": "PASS", "virus": "PASS"}), [], "%s must not be flagged" % label
            )

    def test_30_hostile_input_never_raises(self):
        # Tests [@ANCHOR: hams_helpdesk:inbound_html_shape]
        self.assertEqual(html_shape("<table>" * 3 + "</table>" * 9)["table_depth"], 3)
        self.assertEqual(html_shape("</table></table><table>")["table_depth"], 1)
        self.assertEqual(mail_signals(message_from_bytes(b"\xff\xfe not a message")).get("tables", 0), 0)
        self.assertEqual(inbound_spam_reasons(None, None, None, None), [])
        self.assertLessEqual(html_shape("<table>" * 200000)["tables"], 400000 // len("<table>") + 1)

    def test_30c_the_size_attribute_pattern_has_no_two_adjacent_whitespace_runs(self):
        # Tests [@ANCHOR: hams_helpdesk:inbound_html_shape]
        # Structural, not timed: two adjacent \s* around an optional quote is quadratic on a long run of spaces after "width=".
        self.assertNotIn("\\s*[\"']?\\s*", _SIZE_ATTR_RE.pattern)
        for html, expected in (
            ('<img width="1">', 1), ("<img height = ' 0 px'>", 1), ("<img width=1>", 1), ("<img width=0 >", 1),
            ('<img width="600">', 0), ("<img width=>", 0),
        ):
            self.assertEqual(html_shape(html)["tracking_pixels"], expected, html)

    def test_30b_an_unclosed_tag_does_not_swallow_the_tags_after_it(self):
        # Tests [@ANCHOR: hams_helpdesk:inbound_html_shape]
        # Structural, not timed: a tag's attributes stop at the next "<" (an unclosed "<table" is no tag). Running to the next ">" made every
        # unclosed "<table" scan to the end of the text, which is quadratic on hostile mail.
        shape = html_shape("<table " * 5 + "<img width=1>")
        self.assertEqual((shape["tables"], shape["images"], shape["tracking_pixels"]), (0, 1, 1))

    def test_31_a_convention_hotel_booking_offer_to_exhibitors_is_flagged(self):
        # Tests [@ANCHOR: hams_helpdesk:inbound_housing_solicitation]
        # Real ticket 141: "Hotel Booking Team" mail to the admin@ alias.
        offer = (
            "<html><body><h2>HamCation 2027</h2><p>Dear Exhibitor , Hotel options for HamCation 2027 - February 12-14, "
            "2027 , are now available. We have selected several hotels near the event venue to suit your stay.</p>"
            "<a href='https://example.invalid/x'>View Hotel Options</a><p>If you have any questions about the hotels "
            "or booking process, reply to this email.</p></body></html>"
        )
        reasons = detect_inbound_spam_signals("HamCation 2027", offer)
        self.assertTrue(any("hotel-booking offer to exhibitors" in r for r in reasons), reasons)
        self.assertTrue(inbound_spam_reasons("HamCation 2027", offer, {}))
        # Both halves are needed: a hotel question from a member, or a greeting to an exhibitor, is not flagged.
        self.assertEqual(detect_inbound_spam_signals("Hotel question", "<p>Are hotel rates available near the hamfest?</p>"), [])
        self.assertEqual(detect_inbound_spam_signals("Booth", "<p>Dear Exhibitor, your booth number is 12.</p>"), [])

    def test_32_a_body_of_unclosed_tags_is_read_in_linear_time(self):
        # Tests [@ANCHOR: hams_helpdesk:inbound_detect_spam_signals]
        # No absolute budget (a loaded box failed it): CPU time at two sizes in this process, best of three; linear is
        # 4x for 4x the input, quadratic 16x.
        costs = {}
        for size in (50000, 200000):
            best = None
            for _ in range(3):
                started = time.process_time()
                self.assertEqual(detect_inbound_spam_signals("Hello", "<" * size), [])
                spent = time.process_time() - started
                best = spent if best is None else min(best, spent)
            costs[size] = best
        self.assertLess(costs[200000], 8.0 * max(costs[50000], 0.02), f"not linear: {costs}")
