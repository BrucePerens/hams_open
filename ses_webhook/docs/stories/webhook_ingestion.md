# Story: Ingesting Inbound Email via SES/SNS Webhooks

## Context
Amazon SES (Amazon Simple Email Service) delivers inbound email to this platform as an HTTPS webhook call
from Amazon SNS, rather than over SMTP directly. `ses_webhook` receives that
call, authenticates it, and hands the raw email off to Odoo's standard
`mail.thread.message_process` pipeline for the matched tenant company.

## The Solution
1. **Receiving the notification**: `POST /mail/webhook/sns`
   ([@ANCHOR: COMM_receive_sns_webhook]) authenticates the request via TWO
   independent layers -- a per-domain `token` query parameter (matched by its SHA-256 against `secret_token_hash`), AND a
   real AWS SNS message-signature check (`Signature`/`SigningCertURL`/
   `SignatureVersion`, verified against AWS's documented signing scheme, see
   [@ANCHOR: ses_webhook:COMM_verify_sns_signature] in the module's own
   README) -- before doing anything else. Either failing rejects the
   request with 403; a signature failure alone (valid token, forged/unsigned
   message) is logged separately so a leaked token being actively abused is
   forensically visible. Only then does it auto-confirm SNS subscription
   requests and decode the raw MIME email from the SNS `content` field
   before handing it to `message_process`.
2. **Failing safe toward AWS**: SNS retries a webhook delivery indefinitely
   until it receives a 2xx response, so a processing failure on Odoo's side
   (a `message_process` exception, an unmatched sender)
   must still return HTTP 200 (this applies once the token has been accepted and the body is a JSON object;
   a missing or wrong token gets 403, and an empty or non-JSON body gets 400, see `../../README.md`) -- otherwise SNS would hammer the same failing
   delivery forever. The broad `except Exception` around processing records
   the real failure in `ses.webhook.log` rather than swallowing it, but
   returns 200 either way ([@ANCHOR: COMM_ses_webhook_process_catch_all]),
   except a Bounce or Complaint whose suppression failed: that answers 500 so SNS retries it and the address is not left unsuppressed.
   Every other failure also opens a pager incident when pager_duty is installed, because nobody reads the log unprompted and a member's
   mail would otherwise be lost silently ([@ANCHOR: ses_webhook:COMM_report_processing_failure]). The incident names only the error type, never its text, which can carry a member's address ([@ANCHOR: ses_webhook:COMM_processing_failure_description]).
3. **Administration**: Administrators manage per-domain webhook configuration
   (secret tokens, computed webhook URLs) and review ingestion activity
   (payload type, status, raw payload, error messages) through the module's
   backend list/form views ([@ANCHOR: COMM_ses_webhook_views_render]).

## Impact
Inbound support and community email reaches the right tenant's Helpdesk and
mail threads without exposing SMTP credentials or a directly-reachable mail
server, and a transient processing failure degrades to a logged error rather
than an AWS retry storm.

* **Story:** As an administrator, I want the webhook audit rows (rejected signature, rejected sender, failures) kept when a webhook domain is deleted, still saying which domain and company they were for -> [@ANCHOR: ses_webhook:log_compute_domain_name]. The stored `domain_name` is a computed copy of the domain's name, refreshed whenever the log still has its domain and left unchanged once the domain is deleted and the link is set to null; it takes no arguments, returns nothing, writes only that one field, and cannot fail on an orphaned row. Checked by [@ANCHOR: ses_webhook:test_log_survives_domain_delete], which deletes the domain and asserts the log row survives with its domain name and company intact.

* **Story:** As an administrator, I want a webhook body whose JSON escapes decode to a NUL or a lone surrogate answered with 400 and no log row, so that such a body is an ordinary refusal and not a server error with an exception ticket. *(Reference: ses_webhook/controllers/webhook_api.py -> [@ANCHOR: ses_webhook:storable_payload])*
    * **BDD Criteria:**
        * *Given* a request with a valid domain token whose JSON body holds `"\u0000"` or `"\ud800"` in any key or value
        * *When* it is posted to the SNS webhook
        * *Then* the answer MUST be 400 `Invalid JSON` and no `ses.webhook.log` row is created.

* **Story:** As an administrator, I want the expected SNS topic checked when I save it and shown as proven or not against real deliveries, so that I can confirm the pin works before empty topics are ever refused. *(Reference: `ses_webhook:domain_check_topic_arn`, `ses_webhook:domain_topic_pin_state`, `ses_webhook/tests/test_ses_webhook.py::test_27a_topic_arn_must_be_an_sns_topic_arn_and_the_form_shows_whether_it_is_proven`)* [@ANCHOR: ses_webhook:domain_check_topic_arn] [@ANCHOR: ses_webhook:domain_topic_pin_state]
    * **BDD Criteria:**
        * *Given* a domain
        * *When* `topic_arn` is saved with anything that is not an SNS topic ARN
        * *Then* the save MUST fail with a validation error.
        * *Given* a domain with a topic set
        * *When* signed deliveries arrive
        * *Then* `topic_pin_state` MUST be `unproven` until the first one, `proven` when the newest signed delivery came from the set topic and `mismatch` when it came from another; `last_topic_arn` MUST show that delivery's topic, also to a user who cannot read the logs.
