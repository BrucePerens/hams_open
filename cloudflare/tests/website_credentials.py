# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Keeps a RealTransactionCase from leaving Cloudflare credentials or CDN settings on the shared website."""

# The CDN fields ride along: test_static_host_purge commits cdn_activated=True with static.example.test, and every
# later page of the same run (theme_hams browser tests, manifest and boot-script asserts) then points its assets at that host.
CREDENTIAL_FIELDS = ("cloudflare_api_token_crypt", "cloudflare_zone_id", "cdn_activated", "cdn_url", "cdn_filters")


# [@ANCHOR: cloudflare:restore_credentials_after_test]
# Verified by [@ANCHOR: COMM_test_queue_batching_and_rate_limiting]
def restore_credentials_after_test(case, website):
    """Puts `website`'s Cloudflare credentials back, and commits, when `case` ends.

    The code under test commits (process_queue does), so the write that gives the shared
    website a token and zone outlives the test's rollback. A later test that expects a
    website without credentials (the post-init hook test) then fails, but only when it runs
    after this class. Call it from setUp, after super().setUp(): cleanups run last in, first
    out, so this runs before the harness closes the cursor."""
    original = website.read(list(CREDENTIAL_FIELDS))[0]
    original.pop("id")

    def restore():
        case.env.cr.rollback()
        website.write(original)
        case.env.cr.commit()

    case.addCleanup(restore)
