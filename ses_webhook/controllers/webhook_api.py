# SPDX-License-Identifier: AGPL-3.0-or-later
import base64
import email
import email.policy
import functools
import logging
import json
import re
from datetime import datetime, timedelta, timezone

from cryptography import x509
from cryptography.exceptions import InvalidSignature
from cryptography.hazmat.primitives import hashes
from cryptography.hazmat.primitives.asymmetric import padding

from odoo import http
from odoo.http import request
from odoo.addons.zero_sudo.daemon.ssrf_safe_fetch import urlopen_ssrf_safe

_logger = logging.getLogger(__name__)

# Adversarial security review, 2026-09-03: real AWS SNS subscription-
# confirmation URLs are always on a sns.<region>.amazonaws.com host over
# HTTPS -- anyone holding a domain's shared webhook token (leaked via a
# proxy/access log, browser history, or a compromised AWS console -- the
# token lives in a plain query-string URL, not a signed AWS message) could
# otherwise supply an arbitrary SubscribeURL and make this server fetch it.
# On an EC2-hosted instance with the metadata service reachable, that's a
# real path to steal the instance's own IAM credentials
# (http://169.254.169.254/...), or to probe/attack other internal-only
# services -- a classic SSRF, not a hypothetical.
_SNS_HOST_PATTERN = r"sns\.[a-z0-9-]+\.amazonaws\.com"
_SNS_SUBSCRIBE_URL_RE = re.compile(
    rf"^https://{_SNS_HOST_PATTERN}/", re.IGNORECASE
)

# The SubscribeURL host check above closes the SSRF sub-vector, but on its
# own nothing verifies the request actually came from AWS SNS at all -- the
# trust boundary would be one opaque per-domain token, leakable via a plain
# query-string URL. Real AWS SNS notifications are signed
# (Signature/SigningCertURL/SignatureVersion, verifiable against an
# Amazon-issued X.509 cert); this check is a second, independent layer on
# top of the token, not a replacement for it.
#
# AWS's real SigningCertURL is always of the shape
# https://sns.<region>.amazonaws.com/SimpleNotificationService-<hex>.pem --
# stricter than the bare host check above (a signing-cert fetch has no
# legitimate reason to hit any other path on that host), so this is its
# own, separate regex rather than reusing _SNS_SUBSCRIBE_URL_RE.
_SNS_SIGNING_CERT_URL_RE = re.compile(
    rf"^https://{_SNS_HOST_PATTERN}/SimpleNotificationService-[0-9a-f]+\.pem$",
    re.IGNORECASE,
)

# AWS's documented field set/order for the string-to-sign. Verified
# directly against AWS's own open-source reference implementation
# (aws/aws-sdk-java, aws-java-sdk-sns's SignatureChecker.java,
# publishMessageValues()/subscribeMessageValues()/stringToSign() --
# fetched and read 2026-09-09, not recalled from memory): that code
# builds a TreeMap<String,String> (alphabetically sorted by key) of the
# same field names below and joins "key\nvalue\n" for every entry,
# including the last -- i.e. every value gets a trailing newline, with
# no special-cased final field. The alphabetical order TreeMap produces
# for these exact key sets happens to equal the tuples below (confirmed
# by hand: Message < MessageId < Subject < Timestamp < TopicArn < Type;
# Message < MessageId < SubscribeURL < Timestamp < Token < TopicArn <
# Type), so listing them in that order here and joining the same way
# reproduces AWS's own reference algorithm exactly, not merely "an order
# that happens to verify against messages this code itself produces."
# Subject is the one field signed only when actually present on the
# message (parsedMessage.containsKey(SUBJECT) in the same reference
# code) -- a Notification with no Subject omits it from the signed
# string entirely, it is never signed as an empty string. AWS's own SNS
# Developer Guide additionally documents this same field set/order in
# prose (SubscriptionConfirmation/UnsubscribeConfirmation are treated
# identically -- the reference code's own comment: "no difference, for
# now").
_NOTIFICATION_SIGNED_FIELDS = ('Message', 'MessageId', 'Subject', 'Timestamp', 'TopicArn', 'Type')
_SUBSCRIBE_SIGNED_FIELDS = ('Message', 'MessageId', 'SubscribeURL', 'Timestamp', 'Token', 'TopicArn', 'Type')

# Replay protection: a captured, previously-valid signed SNS payload could
# otherwise be replayed indefinitely, since the signature alone proves AWS
# signed it at SOME point, not that this delivery is the original one, so the
# signed `Timestamp` field's freshness is checked too. AWS's own SNS docs
# recommend validating message freshness for exactly this reason. 15 minutes is
# generous versus SNS's actual end-to-end delivery latency (seconds, occasionally low minutes under retry) while still bounding
# how long a captured payload stays replayable; it does not need to match SNS's own multi-day retry
# window for UNDELIVERED messages, since a delivered-and-replayed message is what this defends
# against, not a legitimate late first delivery.
#
# The 15 minutes is the clock-skew bound (a Timestamp in the future). The past side is wider: after
# an outage of ours longer than 15 minutes SNS retries the same signed message, and rejecting it
# would lose a bounce or complaint suppression for good. A replay inside the wider bound is
# harmless because a MessageId already handled is acknowledged without being processed again
# (receive_sns_webhook), and an old message that was never handled is exactly the retry we want.
_MAX_SNS_MESSAGE_AGE = timedelta(minutes=15)
_MAX_SNS_REDELIVERY_AGE = timedelta(hours=24)

# The only payload_type values ses.webhook.log's own Selection field
# accepts -- anything else attacker-controlled in the JSON body's "Type"
# must be coerced to 'Unknown' before ever reaching a log create() call.
# The log write below must not put an unclamped attacker-supplied string
# into a Selection field: writing payload.get('Type', 'Unknown') directly
# into log_vals['payload_type'] would make a Type outside the four known
# values raise ValueError inside the `finally` block's own log create().
# This is the same "unconstrained attacker string into a Selection field"
# shape that test_03b covers for 'status' (rejected_subscribe_url), handled
# the same way in the sibling field.
_KNOWN_PAYLOAD_TYPES = {'Notification', 'SubscriptionConfirmation', 'UnsubscribeConfirmation'}


# [@ANCHOR: ses_webhook:storable_payload]
# Verified by [@ANCHOR: ses_webhook:COMM_receive_sns_webhook]
def _storable(value):
    """False when a string anywhere in the parsed JSON (key or value) holds a NUL or a lone surrogate, which PostgreSQL
    and psycopg2 cannot store."""
    if isinstance(value, str):
        try:
            value.encode('utf-8')
        except UnicodeEncodeError:
            return False
        return '\x00' not in value
    if isinstance(value, dict):
        return all(_storable(k) and _storable(v) for k, v in value.items())
    if isinstance(value, list):
        return all(_storable(v) for v in value)
    return True


# [@ANCHOR: ses_webhook:build_string_to_sign]
# Verified by [@ANCHOR: ses_webhook:COMM_verify_sns_signature]
def _build_string_to_sign(payload):
    """Builds the canonical newline-delimited string AWS SNS itself signs, per the message's own
    Type. Returns None (never raises) if the Type isn't one AWS signs at all, or if a field the
    Type requires is simply absent -- both are treated as "cannot verify," not a shortcut past
    verification, so the caller fails closed either way."""
    payload_type = payload.get('Type')
    if payload_type == 'Notification':
        signed_fields = _NOTIFICATION_SIGNED_FIELDS
    elif payload_type in ('SubscriptionConfirmation', 'UnsubscribeConfirmation'):
        signed_fields = _SUBSCRIBE_SIGNED_FIELDS
    else:
        return None

    parts = []
    for field in signed_fields:
        if field == 'Subject':
            if 'Subject' not in payload:
                continue
        elif field not in payload:
            return None
        parts.append(field)
        parts.append(str(payload[field]))
    return "\n".join(parts) + "\n"


# [@ANCHOR: ses_webhook:COMM_fetch_sns_signing_cert]
@functools.lru_cache(maxsize=16)
def _fetch_sns_signing_cert(signing_cert_url):
    """Fetches and caches (by URL) an AWS SNS signing certificate's raw PEM bytes.

    The caller (`_verify_sns_signature`) MUST validate `signing_cert_url` against
    `_SNS_SIGNING_CERT_URL_RE` before ever calling this; the fetch itself goes through
    `urlopen_ssrf_safe`, which additionally refuses a private, loopback or link-local address and
    re-checks every redirect hop. Kept as its own small function, separate from the SubscribeURL
    fetch in `receive_sns_webhook` (which is asserted on by existing tests), specifically so tests
    can patch this one function in isolation without disturbing that unrelated assertion or
    fighting `lru_cache`'s memoization across unrelated test cases.

    `lru_cache` does not memoize a raised exception -- a transient fetch failure is retried on the
    next call rather than being "stuck" returning a cached error forever.

    A 200 response with a non-certificate body (e.g. a proxy/CDN error page
    served with HTTP 200 for the cert URL) must not be cached as if it were a
    valid cert: every subsequent message reusing this same SigningCertURL would
    then fail `x509.load_pem_x509_certificate` in the caller for the remainder
    of the process's lifetime, instead of retrying the fetch on the next
    message. So the response is parsed (and the result discarded) here, before
    returning, so a malformed response raises before this function ever returns
    -- `lru_cache` never caches a raised exception. Still returns the raw PEM
    bytes (not the parsed certificate) to keep this function's return type unchanged for existing callers/tests
    (test_33_fetch_sns_signing_cert_caches_by_url asserts on the raw bytes directly); the caller
    parses again, which is cheap and keeps this function's own job purely "fetch a valid cert."
    """
    # Host/path pre-validated by the caller (_verify_sns_signature, against
    # _SNS_SIGNING_CERT_URL_RE) before this function is ever reached. The regex fixes the name, not the address, so the
    # fetch itself also refuses a private or loopback address and re-checks every redirect hop.
    with urlopen_ssrf_safe(signing_cert_url, "ses_webhook_sns_signing_cert", https_only=True, timeout=10) as resp:
        cert_pem = resp.read(_MAX_SNS_CERT_BYTES)
    x509.load_pem_x509_certificate(cert_pem)
    return cert_pem


# A signing certificate is a couple of kilobytes of PEM; anything larger is not one and is cut off before it is parsed.
_MAX_SNS_CERT_BYTES = 65536

# Largest request body the webhook reads: four times the 256 KB AWS SNS allows.
_MAX_WEBHOOK_BODY_BYTES = 1024 * 1024


# [@ANCHOR: ses_webhook:COMM_verify_sns_signature]
def _verify_sns_signature(payload):
    """Verifies an AWS SNS message's own `Signature` field against the certificate its
    `SigningCertURL` names, per AWS's documented HTTP(S) signing scheme (SignatureVersion 1 =
    SHA1withRSA, SignatureVersion 2 = SHA256withRSA, both RSASSA-PKCS1-v1_5 -- `padding.PKCS1v15`
    is the `cryptography` library's name for that same padding scheme).

    Fails closed: any missing required field, a `SigningCertURL` that isn't a real
    `sns.<region>.amazonaws.com` signing-cert URL, an unreachable/malformed/expired certificate,
    an unsupported `SignatureVersion`, a signed `Timestamp` outside `_MAX_SNS_MESSAGE_AGE` of now
    (replay defense -- see the module-level comment on `_MAX_SNS_MESSAGE_AGE`), or an actual
    signature mismatch all return False. Never raises -- callers get a plain boolean gate,
    identical in shape to the token check this supplements.
    """
    try:
        signature_b64 = payload.get('Signature')
        signing_cert_url = payload.get('SigningCertURL')
        signature_version = payload.get('SignatureVersion', '1')

        if not signature_b64 or not signing_cert_url:
            return False

        if not _SNS_SIGNING_CERT_URL_RE.match(signing_cert_url):
            _logger.warning(
                "SES Webhook: refusing to trust a SigningCertURL that isn't a real AWS SNS "
                "signing-cert host: %s", signing_cert_url,
            )
            return False

        string_to_sign = _build_string_to_sign(payload)
        if string_to_sign is None:
            return False

        # Replay defense: reject before spending a fetch+RSA-verify on a signed message that is
        # already known-stale. `Timestamp` is itself one of the signed fields (see
        # _NOTIFICATION_SIGNED_FIELDS/_SUBSCRIBE_SIGNED_FIELDS above), so an attacker replaying a
        # captured payload cannot move this value forward without invalidating the signature this
        # function verifies below -- checking it here first is purely an ordering choice for
        # cheap-check-first, not a weaker guarantee than checking it after the signature.
        try:
            message_time = datetime.fromisoformat(payload['Timestamp'].replace('Z', '+00:00'))
        except (ValueError, AttributeError):
            _logger.warning(
                "SES Webhook: SNS message has an unparseable Timestamp: %r.", payload.get('Timestamp'),
            )
            return False
        age = datetime.now(timezone.utc) - message_time
        if age > _MAX_SNS_REDELIVERY_AGE or -age > _MAX_SNS_MESSAGE_AGE:
            _logger.warning(
                "SES Webhook: refusing a SNS message outside the freshness window "
                "(older than %s, or dated more than %s in the future; Timestamp=%s, age=%s) "
                "-- likely a replayed or clock-skewed delivery.",
                _MAX_SNS_REDELIVERY_AGE, _MAX_SNS_MESSAGE_AGE, payload['Timestamp'], age,
            )
            return False

        if signature_version == '1':
            hash_algorithm = hashes.SHA1()
        elif signature_version == '2':
            hash_algorithm = hashes.SHA256()
        else:
            _logger.warning("SES Webhook: unsupported SignatureVersion %r.", signature_version)
            return False

        cert_pem = _fetch_sns_signing_cert(signing_cert_url)
        certificate = x509.load_pem_x509_certificate(cert_pem)

        now = datetime.now(timezone.utc)
        if now < certificate.not_valid_before_utc or now > certificate.not_valid_after_utc:
            _logger.warning(
                "SES Webhook: SigningCertURL's certificate is expired or not yet valid: %s",
                signing_cert_url,
            )
            return False

        public_key = certificate.public_key()
        signature = base64.b64decode(signature_b64, validate=True)

        public_key.verify(signature, string_to_sign.encode('utf-8'), padding.PKCS1v15(), hash_algorithm)
        return True
    except InvalidSignature:
        return False
    except Exception as e:  # audit-ignore-catch-all: fail-closed -- ANY parse/network/crypto error here means "not verified," never "trust it anyway."
        _logger.warning("SES Webhook: signature verification raised %s: %s", type(e).__name__, e)
        return False


# [@ANCHOR: ses_webhook:verdict]
# Verified by [@ANCHOR: ses_webhook:test_verdict]
def _verdict(ses_message, name):
    """The SES receipt verdict status ('PASS', 'FAIL', 'GRAY', 'PROCESSING_FAILED'), or '' when absent or malformed."""
    receipt = ses_message.get('receipt')
    verdict = receipt.get(name) if isinstance(receipt, dict) else None
    status = verdict.get('status') if isinstance(verdict, dict) else None
    return status if isinstance(status, str) else ''


# [@ANCHOR: ses_webhook:failed_sender_check]
def _failed_sender_check(ses_message):
    """Why the mail must be refused, or '' to accept it: a DMARC FAIL when the sender's policy
    (receipt.dmarcPolicy) is quarantine or reject, or an SPF FAIL not rescued by a DKIM PASS (a forwarder
    breaks SPF but keeps DKIM; DKIM GRAY or FAIL gives no proof of the From domain, and message_process posts
    as the member the From names). A DKIM PASS beside a DMARC FAIL (unaligned signer) does not rescue it. A DMARC FAIL under policy
    none or a missing policy is accepted (logged at info), as are PASS, GRAY (a domain with no DMARC
    record), PROCESSING_FAILED and missing verdicts."""
    if _verdict(ses_message, 'dmarcVerdict') == 'FAIL':
        receipt = ses_message.get('receipt')
        policy = receipt.get('dmarcPolicy') if isinstance(receipt, dict) else None
        if policy in ('quarantine', 'reject'):
            return 'SES reports a DMARC FAIL verdict under policy %s.' % policy
        _logger.info("SES Webhook: DMARC FAIL accepted because the sender's policy is %s.", policy or 'missing')
    if _verdict(ses_message, 'spfVerdict') == 'FAIL' and not (
            _verdict(ses_message, 'dkimVerdict') == 'PASS' and _verdict(ses_message, 'dmarcVerdict') != 'FAIL'):
        return 'SES reports an SPF FAIL with no passing, DMARC-consistent DKIM signature.'
    return ''


# Domains already logged as having no expected topic ARN (logged once per process).
_UNPINNED_TOPIC_LOGGED = set()


# [@ANCHOR: ses_webhook:COMM_processing_failure_description]
# The pager incident text reaches the helpdesk ticket, its chatter and the paging channels, so it names the error TYPE
# only: the error's own text can carry the member's address or a database row (a unique-key DETAIL line). The full
# message stays in the server log and in the failed ses.webhook.log row.
def _processing_failure_description(domain_name, message_id, error):
    return (
        f"SNS message {message_id} for domain {domain_name} failed ({type(error).__name__}). "
        "SNS was answered 200 so it will not retry; the error text and the raw payload are in the failed "
        "ses.webhook.log row."
    )


# [@ANCHOR: ses_webhook_webhook_api_ses_webhook_controller]
class SesWebhookController(http.Controller):
    
    @http.route('/mail/webhook/sns', type='http', auth='public', methods=['POST'], csrf=False, max_content_length=_MAX_WEBHOOK_BODY_BYTES)
    def receive_sns_webhook(self, **kwargs):
        # [@ANCHOR: ses_webhook:COMM_receive_sns_webhook]
        """
        Receives Amazon SNS webhooks for incoming SES emails.
        Validates the secret token against configured domains,
        and routes to the appropriate tenant company.
        """
        token = request.httprequest.args.get('token')
        
        if not token:
            _logger.warning("SES Webhook denied: Missing token.")
            return request.make_response("Forbidden", status=403)

        # Service account, in place of the .sudo() this used to need. It
        # holds both base.group_user and its own dedicated group, which
        # carries a second, unconditional ir.rule
        # (ses_webhook_domain_rule_svc / ses_webhook_log_rule_svc) -- Odoo
        # ORs together the domains of every group-scoped rule a user
        # matches, so this account's effective access is unconditional
        # cross-tenant, with no company enumerated anywhere. See
        # security/ses_webhook_security.xml and
        # models/ses_webhook_domain.py's _sync_service_account_companies()
        # for the company_ids-growth mechanism this depends on for
        # with_company() below.
        svc_uid = request.env['zero_sudo.security.utils']._get_service_uid(
            'ses_webhook.user_ses_webhook_service_internal'
        )

        # 1. Validate Secret Token against configured domains. This lookup
        # runs BEFORE the requesting company is known (the token is what
        # determines it), so it must see every tenant's ses.webhook.domain
        # record regardless of company -- exactly what the service
        # account's unconditional rule provides.
        domain = request.env['ses.webhook.domain'].with_user(svc_uid).search([('secret_token_hash', '=', request.env['ses.webhook.domain']._token_hash(token))], limit=1)
        if not domain:
            _logger.warning("SES Webhook denied: Invalid token.")
            return request.make_response("Forbidden", status=403)
            
        # The body is read only for a caller that holds a valid token; the route's max_content_length
        # makes Werkzeug refuse anything larger with 413 (AWS SNS itself sends at most 256 KB).
        raw_data = request.httprequest.get_data(as_text=True)
        if not raw_data.strip():
            return request.make_response("Empty payload", status=400)
            
        try:
            payload = json.loads(raw_data)
        except (ValueError, RecursionError):  # deep nesting raises RecursionError, not a ValueError
            return request.make_response("Invalid JSON", status=400)

        if not isinstance(payload, dict):
            # A JSON array/string/number is valid JSON but not a valid SNS
            # message shape -- every .get() below assumes a dict. Found in
            # passing while adding signature verification: previously this
            # would 500 instead of 400 (e.g. raw_data == '[]').
            return request.make_response("Invalid JSON", status=400)

        # A JSON escape (\u0000, \ud800) can decode to text the database cannot hold; the log row below would be a 500.
        if not _storable(payload):
            return request.make_response("Invalid JSON", status=400)

        payload_type = payload.get('Type', 'Unknown')
        if payload_type not in _KNOWN_PAYLOAD_TYPES:
            payload_type = 'Unknown'
        message_id = payload.get('MessageId', 'Unknown')

        # 2. Verify the message is actually signed by AWS SNS -- a second,
        # independent layer on top of the per-domain token above (neither
        # replaces the other; see the module-level comment on
        # _verify_sns_signature). Deliberately checked BEFORE any
        # processing below, and logged with its own distinct
        # 'rejected_signature' status so a real forgery attempt against a
        # known-valid token is forensically visible, not silently 403'd
        # with no trace the way a plain bad-token request is.
        if not _verify_sns_signature(payload):
            _logger.warning(
                "SES Webhook denied: SNS signature verification failed for domain %s "
                "(Type=%s, MessageId=%s) -- token was valid, but the message itself was "
                "not verifiably signed by AWS SNS.",
                domain.name, payload_type, message_id,
            )
            request.env['ses.webhook.log'].with_user(svc_uid).create({
                'name': message_id,
                'payload_type': payload_type,
                'raw_payload': raw_data,
                'domain_id': domain.id,
                'status': 'rejected_signature',
                'error_message': 'AWS SNS message signature verification failed.',
            })
            return request.make_response("Forbidden", status=403)

        # The signature proves AWS signed it, not which topic: a token holder could deliver through their
        # own SNS topic. Pin the signed TopicArn to the domain's configured one; with none set, accept any
        # topic as before and say so once per domain.
        if domain.topic_arn and payload.get('TopicArn') != domain.topic_arn:
            _logger.warning(
                "SES Webhook denied: TopicArn %s is not the expected topic for domain %s (MessageId=%s).",
                payload.get('TopicArn'), domain.name, message_id,
            )
            request.env['ses.webhook.log'].with_user(svc_uid).create({
                'name': message_id,
                'payload_type': payload_type,
                'raw_payload': raw_data,
                'domain_id': domain.id,
                'status': 'rejected_topic',
                'topic_arn': payload.get('TopicArn'),
                'error_message': 'TopicArn is not the domain\'s expected SNS topic.',
            })
            return request.make_response("Forbidden", status=403)
        if not domain.topic_arn and domain.id not in _UNPINNED_TOPIC_LOGGED:
            _UNPINNED_TOPIC_LOGGED.add(domain.id)
            _logger.info("SES Webhook: domain %s has no expected topic ARN set; accepting any SNS topic.", domain.name)

        # SNS delivers at least once, and retries when a 2xx is slow: a MessageId already handled for
        # this domain is acknowledged without processing it again (a second message_process would
        # create a duplicate record, a second registration nudge). A failed one is reprocessed. Two simultaneous deliveries
        # take turns on the domain row inside _already_handled; the later one is run again by Odoo and finds the log.
        if payload_type == 'Notification' and request.env['ses.webhook.log'].with_user(svc_uid)._already_handled(domain.id, message_id):
            _logger.info("SES Webhook: MessageId %s already handled for domain %s; acknowledged.", message_id, domain.name)
            return request.make_response("OK", status=200)

        # Create Log Record
        log_vals = {
            'name': message_id,
            'payload_type': payload_type,
            'raw_payload': raw_data,
            'domain_id': domain.id,
            'topic_arn': payload.get('TopicArn'),
        }

        # A failed bounce/complaint suppression must not be acknowledged: SNS would drop the event and the address would be mailed again.
        suppression_failed = False
        try:
            if payload_type == 'SubscriptionConfirmation':
                subscribe_url = payload.get('SubscribeURL')
                if subscribe_url and _SNS_SUBSCRIBE_URL_RE.match(subscribe_url):
                    # Real, explicit timeout -- without one, a
                    # SubscribeURL pointing at a server that accepts the
                    # connection and never responds would hang this worker
                    # indefinitely (every outbound call needs a timeout).
                    # The regex fixes the host name, not the address it resolves to; this fetch also refuses a private or
                    # loopback address and re-checks every redirect hop. `with` closes the response, which a plain
                    # urlopen() call would leave open.
                    with urlopen_ssrf_safe(subscribe_url, "ses_webhook_sns_subscribe", https_only=True, timeout=10):
                        pass
                    _logger.info("Successfully confirmed SNS subscription for domain %s.", domain.name)
                    log_vals.update({'status': 'success'})
                elif subscribe_url:
                    _logger.warning(
                        "SES Webhook: refusing to fetch a SubscribeURL that isn't a real "
                        "AWS SNS host for domain %s: %s", domain.name, subscribe_url,
                    )
                    log_vals.update({'status': 'rejected_subscribe_url'})
                else:
                    _logger.warning("SES Webhook: SubscriptionConfirmation with an empty SubscribeURL for domain %s.", domain.name)
                    log_vals.update({'status': 'rejected_subscribe_url', 'error_message': 'No SubscribeURL in the confirmation.'})

            elif payload_type == 'Notification':
                ses_message_str = payload.get('Message', '{}')
                ses_message = json.loads(ses_message_str)

                # SES event notifications (bounce/complaint/delivery -- see
                # docs/proposals/EMAIL_SEND_RECEIVE.md's "Bounce and
                # complaint handling" section) arrive on this same SNS
                # topic shape as inbound mail, distinguished by
                # 'notificationType' instead of a 'content' field. Must be
                # checked first: a Bounce/Complaint payload has no
                # 'content' at all, so falling through to the raw-email
                # branch below would just silently log it as "no content
                # field found" and lose the suppression signal entirely.
                notification_type = ses_message.get('notificationType')
                if notification_type in ('Bounce', 'Complaint'):
                    suppression_failed = True
                    suppressed = self._handle_ses_event_notification(notification_type, ses_message)
                    _logger.info(
                        "SES %s notification for domain %s: suppressed %d address(es).",
                        notification_type, domain.name, len(suppressed),
                    )
                    suppression_failed = False
                    log_vals.update({'status': 'success'})
                    return request.make_response("OK", status=200)

                raw_email = ses_message.get('content')

                if not raw_email:
                    _logger.warning("SES Webhook received Notification with no 'content' field for domain %s.", domain.name)
                    log_vals.update({'status': 'ignored', 'error_message': 'No content field found.'})
                elif (failed_check := _failed_sender_check(ses_message)):
                    # SES's own verdicts say the mail is forged: never hand it to message_process,
                    # which would post it as whichever user the From header names.
                    _logger.warning(
                        "SES Webhook: refused mail for domain %s (MessageId=%s): %s.",
                        domain.name, message_id, failed_check,
                    )
                    log_vals.update({'status': 'rejected_sender', 'error_message': failed_check})
                else:
                    email_bytes = raw_email.encode('utf-8')

                    # SES_WEBHOOK_SENDER_REGISTRATION.md section 1: detect
                    # the unmatched-sender case explicitly, before ever
                    # calling message_process() -- that method's own sender
                    # resolution (_mail_find_user_for_gateway) does NOT
                    # fail closed on a no-match, it silently falls back to
                    # the caller's own ambient uid and still creates a
                    # record, just misattributed. Parses the same bytes
                    # message_process() is about to parse again internally
                    # (a real, named tradeoff, not an oversight -- see that
                    # doc) using the exact same email.message_from_bytes(...,
                    # policy=email.policy.SMTP) + message_parse() sequence
                    # message_process() itself uses, so this gate's notion
                    # of "the sender" matches message_process()'s own
                    # exactly rather than a second, subtly different parse.
                    #
                    # Privilege boundary: a narrow service account is preferred over
                    # .sudo() (the standing zero-sudo philosophy), so
                    # message_parse() runs under with_user(svc_uid). That is
                    # sufficient: Odoo core's own message_parse()
                    # (mail/models/mail_thread.py) already calls
                    # self.env['mail.alias.domain'].sudo()._find_aliases(...)
                    # INTERNALLY, so the caller's own privilege on
                    # mail.alias.domain is not relevant. message_parse()
                    # succeeds under plain with_user(svc_uid) on a real,
                    # unmocked raw email (test_04/test_05's own fixtures) --
                    # no .sudo() and no new service account needed at all here.
                    parsed_message = email.message_from_bytes(email_bytes, policy=email.policy.SMTP)
                    msg_dict = request.env['mail.thread'].with_user(svc_uid).message_parse(parsed_message)
                    email_from = msg_dict.get('email_from')
                    matched_user = (
                        request.env['mail.thread']._mail_find_user_for_gateway(email_from)
                        if email_from else request.env['res.users']
                    )

                    if not matched_user:
                        # Unregistered/unmatched sender: hold the
                        # submission and actively nudge them toward
                        # registration (section 2/3/4), rather than
                        # letting message_process() silently create a
                        # record attributed to nobody in particular.
                        request.env['ses.webhook.pending_submission'].with_user(svc_uid).with_company(
                            domain.company_id
                        ).create_and_notify(
                            sender_email=email_from or False,
                            raw_content=raw_email,
                            domain=domain,
                        )
                        _logger.info(
                            "SES Webhook: unmatched sender for domain %s -- routed to registration nudge, not message_process.",
                            domain.name,
                        )
                        log_vals.update({
                            'status': 'ignored',
                            'error_message': f'Unregistered sender ({email_from or "unknown"}): routed to registration nudge.',
                        })
                        return request.make_response("OK", status=200)

                    # Matched sender: proceed exactly as before.
                    # RESOLVED (user decision): restore .sudo() here, with
                    # an explicit bypass tag. Verified directly against
                    # Odoo 19's own mail_thread.py (_message_route_process)
                    # that a bare, unsudoed call here achieves NO privilege
                    # reduction at all -- `ModelCtx.sudo()` fires
                    # unconditionally whenever an alias matched (true by
                    # construction in this branch), so the record write
                    # already runs under full ACL bypass either way. What
                    # removing .sudo() actually did was break sender
                    # attribution: `if self.env.is_system(): ModelCtx =
                    # Model.with_user(related_user)` -- the branch that
                    # attributes the record to the real matched sender --
                    # is gated on the calling env holding su or
                    # base.group_system, neither of which this public
                    # route's env holds without .sudo() here. Restoring it
                    # fixes that regression at no additional privilege cost
                    # (mail_thread.py was always going to elevate
                    # internally regardless) -- the alternative,
                    # granting the service account base.group_system
                    # itself just to satisfy is_system(), would have been a
                    # much bigger and genuinely worse grant.
                    # This also means with_company()'s own AccessError
                    # (its docstring: "may trigger an AccessError if not
                    # done in a sudoed environment") can no longer fire
                    # here, so _sync_service_account_companies()'s
                    # company_ids-growth mechanism (built to dodge exactly
                    # that error) is now confirmed dead weight for this
                    # specific call path -- not removed here, a separate
                    # follow-on cleanup if wanted.
                    request.env['mail.thread'].sudo().with_company(domain.company_id).message_process(None, email_bytes)  # burn-ignore-sudo: verified no additional privilege vs. mail_thread.py's own unconditional internal sudo() on any alias match; restores correct sender attribution. See night_shift_todo.md.
                    _logger.info("Successfully processed incoming email from SNS Webhook for domain %s.", domain.name)
                    log_vals.update({'status': 'success'})
                    
            elif payload_type == 'UnsubscribeConfirmation':
                _logger.info("Received UnsubscribeConfirmation for domain %s.", domain.name)
                log_vals.update({'status': 'ignored'})
            else:
                # This branch is currently unreachable in practice. _verify_sns_signature (called
                # above, before this branch) rejects with 403 for any
                # Type outside the three signed types (SignatureChecker
                # can't build a string-to-sign for one), so payload_type
                # can no longer actually be 'Unknown' by the time this
                # code runs. Left in place as defensive dead code rather
                # than removed -- a future change to the signature-gate
                # ordering/scope would silently reopen this path, and it
                # costs nothing to keep a sane fallback for that case.
                # See receive_sns_webhook.md's own claim for the full
                # analysis.
                log_vals.update({'status': 'ignored', 'error_message': 'Unknown payload type'})
                
        # Must return 200 to AWS regardless of what fails inside (a
        # non-2xx response makes SNS retry indefinitely) -- any failure
        # is logged to ses.webhook.log with status='failed' instead.
        except Exception as e:  # audit-ignore-catch-all: Tested by [@ANCHOR: ses_webhook_process_catch_all]  # fmt: skip
            _logger.exception("Failed to process SNS Webhook %s for domain %s", message_id, domain.name)
            log_vals.update({'status': 'failed', 'error_message': str(e)})
            if not suppression_failed:
                # 200 stays (SNS must not retry), but nobody reads the log unprompted, so a lost member mail would go
                # unnoticed: open a pager incident. A suppression failure answers 500 and SNS retries it, so it is not reported.
                self._report_processing_failure(domain.name, message_id, e)
            
        finally:
            # log_vals['company_id'] is a related field computed from
            # domain_id.company_id, which can be any tenant company -- the
            # same cross-tenant access the domain lookup above needed,
            # provided by the same service account's unconditional rule.
            request.env['ses.webhook.log'].with_user(svc_uid).create(log_vals)

        if suppression_failed:
            return request.make_response("Suppression failed", status=500)
        return request.make_response("OK", status=200)

    # [@ANCHOR: ses_webhook:COMM_report_processing_failure]
    def _report_processing_failure(self, domain_name, message_id, error):
        """Open a pager incident for a notification that could not be processed (the raw payload stays in ses.webhook.log).

        Returns False without pager_duty installed or when the incident cannot be opened (logged); never raises, because the
        200 answer and the failed log row must still happen.
        """
        try:
            if "pager.incident" not in request.env:
                return False
            incidents = request.env['zero_sudo.security.utils']._get_service_env(
                "pager_duty.user_pager_service_internal"
            )["pager.incident"]
            # Odoo 19's Many2many.write_real() re-checks res.partner read as the transaction's default env, so the pager
            # service account must be that env while it posts on the incident (hams_base does the same).
            transaction = incidents.env.transaction
            previous = transaction.default_env
            transaction.default_env = incidents.env
            try:
                incidents.report_incident({
                    "source": "SES webhook: inbound mail not processed",
                    "severity": "high",
                    "description": _processing_failure_description(domain_name, message_id, error),
                })
            finally:
                transaction.default_env = previous
            return True
        except Exception:  # audit-ignore-catch-all: alerting must not change the 200 answer or lose the failed log row; the original failure is already logged
            _logger.exception("Could not open the pager incident for SES webhook message %s", message_id)
            return False

    # [@ANCHOR: ses_webhook:COMM_handle_ses_event_notification]
    def _handle_ses_event_notification(self, notification_type, ses_message):
        """Suppresses future sends to addresses SES reports as bounced/complained, using
        Odoo's own mail.blacklist -- the same suppression list message_process() and every
        outbound send already consult, so no new send-time check is needed anywhere else.

        A spam complaint is always suppressed immediately, regardless of count: a single
        complaint is a real signal a recipient doesn't want this mail, and repeat complaints
        are exactly what AWS SES account-level reputation monitoring escalates on.

        For bounces, only 'Permanent' bounceType is suppressed -- SES's own documented
        distinction: Permanent means the address is invalid/doesn't exist and will never
        succeed, Transient means a temporary condition (mailbox full, temporary block) that
        may well succeed on a later retry, so blacklisting on every transient bounce would
        wrongly and permanently silence a recipient who's still reachable.
        """
        svc_uid = request.env['zero_sudo.security.utils']._get_service_uid(
            'ses_webhook.user_ses_webhook_service_internal'
        )
        blacklist = request.env['mail.blacklist'].with_user(svc_uid)
        suppressed = []

        if notification_type == 'Complaint':
            complaint = ses_message.get('complaint', {})
            for recipient in complaint.get('complainedRecipients', []):
                addr = recipient.get('emailAddress')
                if addr:
                    blacklist._add(addr, message="Suppressed: SES spam complaint (feedbackId %s)." % complaint.get('feedbackId', 'unknown'))
                    suppressed.append(addr)

        elif notification_type == 'Bounce':
            bounce = ses_message.get('bounce', {})
            if bounce.get('bounceType') == 'Permanent':
                for recipient in bounce.get('bouncedRecipients', []):
                    addr = recipient.get('emailAddress')
                    if addr:
                        blacklist._add(addr, message="Suppressed: SES permanent (hard) bounce -- %s" % recipient.get('diagnosticCode', 'no diagnostic code'))
                        suppressed.append(addr)

        return suppressed
