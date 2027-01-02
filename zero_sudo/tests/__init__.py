# -*- coding: utf-8 -*-
# Part of Odoo. See LICENSE file for full copyright and licensing details.
#
# This file is part of hams_open, an open source module.
# SPDX-License-Identifier: AGPL-3.0-or-later


import logging
import psycopg2
from odoo.tests.test_cursor import TestCursor

from . import real_transaction
from . import hypothesis_profile
from . import test_hypothesis_profile
from . import test_i18n_pot_fresh
from . import test_integration
from . import test_nginx_proxy_command
from . import test_json_rpc_client
from . import test_cron_service_access
from . import test_cron_runs_clean
from . import test_persona_support
from . import test_personas
from . import test_persona_sweeps
from . import test_purge_cron_migration
from . import test_security_utils
from . import test_login_cooldown_client_ip
from . import test_tesc_warning_filter
from . import test_service_uid_no_default_env
from . import test_service_account_security_notices
from . import test_session_cookie_hardening
from . import test_robots_txt_policy
from . import test_security_branches
from . import test_glyph_normalizer
from . import test_repeater_page_text
from . import test_ssrf_safe_fetch
from . import test_ssrf_safe_fetch_aia
from . import test_club_spam
from . import test_secret_store
from . import test_core_secrets_from_store
from . import test_data_failure
from . import test_module_secrets
from . import test_module_secrets_paypal  # noqa: E402
from . import test_secret_broker
from . import test_tdd_fixes
from . import test_views
from . import layout_seo
from . import test_layout_seo
from . import test_facility
from . import test_harness_setup_classes
from . import test_ir_module_doc_helpers
from . import test_controllers
from . import test_offline_store_hoot
from . import test_tour_abort_gate
from . import test_chrome_flags
from . import test_hoot_empty_run_guard
from . import test_confirm_submit_csp
from . import svg_corpus
from . import test_svg_sanitizer
from . import test_css_sanitizer
from . import test_sanitizer_functions
from . import common
from . import dummy_daemon

_logger = logging.getLogger(__name__)

# ====================================================================================
# THE CURSOR MONITOR TRAP
# ====================================================================================
# Dynamically monkey-patches Odoo's native TestCursor to detect transaction impedance.
# If a test requires RealTransactionCase but is using a standard HttpCase/TransactionCase,
# the resulting thread-locking or savepoint-bypass will throw specific psycopg2 errors.
# We catch these and emit a highly visible AI/Developer hint to instantly halt debugging.

# The patch is applied unconditionally rather than behind an `if` on the TestCursor class:
# the `from odoo.tests.test_cursor import TestCursor` above already raises ImportError
# immediately if that class doesn't exist, and a class object is always truthy, so such a
# guard could never be False. A guard would also hide `_monitored_test_execute` from
# check_function_test_anchors.py/check_claims_freshness.py's own anchor-coverage
# scan (`_direct_functions` recurses into a nested ClassDef but not an `if` block,
# so a function defined inside one is invisible to that tooling entirely).
_original_test_cursor_execute = TestCursor.execute


# [@ANCHOR: zero_sudo:monitored_test_execute]
def _monitored_test_execute(self, *args, **kwargs):
    # Pass everything through, as TestCursor.execute itself does. Odoo core
    # passes log_exceptions by keyword (ir.cron._acquire_one_job does), and
    # the old (query, params=None) signature turned every such call into a
    # TypeError under test.
    try:
        return _original_test_cursor_execute(self, *args, **kwargs)
    except psycopg2.Error as e:
        # 40001: SerializationFailure (Concurrent Update Deadlock)
        # 55P03: LockNotAvailable (Row-level lock held by another thread)
        # 23505: UniqueViolation (Often happens when raw SQL bypasses the savepoint)
        pgcode = e.pgcode
        if pgcode in ("40001", "55P03", "23505"):
            hint = (
                "\n" + "=" * 80 + "\n"
                "🚨 [FRAMEWORK HINT] TRANSACTION IMPEDANCE DETECTED 🚨\n"
                f"A PostgreSQL conflict ({e.pgcode}) occurred inside the isolated TestCursor.\n"
                "This almost always means a background thread, daemon, or raw SQL bypassed\n"
                "the uncommitted test savepoint, creating an invisible data collision.\n\n"
                "💡 FIX: Stop debugging the logic. Convert this test class to inherit from\n"
                "         `zero_sudo.tests.real_transaction.RealTransactionCase`.\n"
                + "=" * 80
                + "\n"
            )
            # Emit directly to the logger so the FailureExtractor catches it instantly
            _logger.critical(hint)
        raise


TestCursor.execute = _monitored_test_execute
from . import test_browser_js_timeout_message  # noqa: E402  (after the cursor monitor above)
from . import test_wait_ready_polling  # noqa: E402
from . import test_load_factor  # noqa: E402
from . import test_chrome_init_retry_teardown  # noqa: E402
from . import chrome_pool  # noqa: E402
from . import test_chrome_pool  # noqa: E402
from . import test_werkzeug_thread_wait  # noqa: E402
from . import test_debug_assets_propagation  # noqa: E402
from . import test_navigator_overrides  # noqa: E402
from . import test_svg_review_findings  # noqa: E402
from . import test_harness_helpers  # noqa: E402
from . import test_rpc_public  # noqa: E402
from . import test_security_dashboard_hoot  # noqa: E402
from . import test_trust_units  # noqa: E402

from . import test_security_utils_units  # noqa: E402
from . import test_css_sanitizer_units  # noqa: E402
from . import test_svg_sanitizer_units  # noqa: E402
from . import test_secret_broker_units  # noqa: E402
from . import test_secret_provision_units  # noqa: E402
from . import test_secret_store_units  # noqa: E402
from . import test_dashboard_doc_link_rel  # noqa: E402
from . import test_daemon_stop_and_poll_guards  # noqa: E402
from . import test_environ_secrets  # noqa: E402
from . import test_mail_server_secrets  # noqa: E402
from . import test_module_secrets_simulated_band  # noqa: E402
from . import test_module_secrets_pdns  # noqa: E402
from . import test_module_secrets_crypto  # noqa: E402
from . import test_module_secrets_ipv6net  # noqa: E402
from . import test_module_secrets_relay_bridge  # noqa: E402
from . import test_module_secrets_stripe_endpoints  # noqa: E402
from . import test_doc_loader_branches  # noqa: E402
from . import test_doc_install_flow  # noqa: E402
from . import test_odoo_rpc_client  # noqa: E402
