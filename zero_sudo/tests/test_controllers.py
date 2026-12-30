# -*- coding: utf-8 -*-
# Part of Odoo. See LICENSE file for full copyright and licensing details.
#
# This file is part of hams_open, an open source module.
# SPDX-License-Identifier: AGPL-3.0-or-later

import hashlib
import re
from odoo.tests.common import JsonRpcException, tagged
from odoo.addons.zero_sudo.tests.real_transaction import RealTransactionCase


@tagged("post_install", "-at_install")
class TestZeroSudoControllers(RealTransactionCase):

    def _forget_login_throttle(self, login):
        """Removes the failure counters a wrong-password sign-in leaves behind.

        When ham_onboarding is installed, every failed password sign-in COMMITS a `ham.invite.throttle` row keyed by the
        login, and one for the site-wide failed-sign-in spike count (`logintrouble:failed`, ham_onboarding's login_trouble.py).
        The rows are created by raw SQL inside a request, so the harness cannot track them: it fails the test in
        teardown ("Database pollution detected") and, if it survives, makes ham_onboarding's own login-throttle test see two
        rows. zero_sudo does not depend on ham_onboarding, so the model is only touched when it is in the registry.
        Registered with addCleanup, which runs before the harness's leak check."""
        if "ham.invite.throttle" not in self.env:
            return
        key = "login:" + hashlib.sha256(login.strip().lower().encode("utf-8", "replace")).hexdigest()[:40]
        self.env.cr.execute(  # audit-ignore-sql: # Tested by [@ANCHOR: zero_sudo:COMM_test_automated_cleanup] # fmt: skip
            "DELETE FROM ham_invite_throttle WHERE name IN (%s, %s)", (key, "logintrouble:failed")
        )
        self.env.cr.commit()

    # Tests [@ANCHOR: zero_sudo_main_zero_sudo_home]
    def test_01_web_login_interceptor(self):
        # [@ANCHOR: zero_sudo:COMM_test_web_login_interceptor_check]
        # ---
        # # Verified by [@ANCHOR: zero_sudo:COMM_test_web_login_interceptor_check]
        # ---
        # [@ANCHOR: zero_sudo:COMM_test_web_login_interceptor]
        # ---
        # # Verified by [@ANCHOR: zero_sudo:COMM_test_web_login_interceptor]
        # ---
        # Tests [@ANCHOR: zero_sudo:COMM_web_login_interceptor]
        # ---
        # Tests [@ANCHOR: zero_sudo:COMM_web_login_interceptor_check]
        # ---
        # Tests [@ANCHOR: zero_sudo:COMM_story_login_blocking]
        # ---
        # Tests [@ANCHOR: zero_sudo:COMM_journey_service_account_lifecycle]
        # ---
        # Tests [@ANCHOR: zero_sudo:COMM_zero_sudo_security_log_global]
        # ---
        # Tests [@ANCHOR: zero_sudo:hams_http_case_url_open]
        """Verify that service accounts cannot log into the web interface."""
        # [@ANCHOR: zero_sudo:COMM_test_is_service_account_field]
        # ---
        # # Verified by [@ANCHOR: zero_sudo:COMM_test_is_service_account_field]
        # ---
        # Tests [@ANCHOR: zero_sudo:COMM_is_service_account_field]

        login = "test_service_block"
        password = "test_password"

        # 1. Create a service account
        # We create it as a human first, then toggle to Service Account
        # to bypass the automatic password randomization in create()
        # so we can actually test the controller-level blocking.
        user = self.env["res.users"].create(
            {
                "name": "Test Service Block",
                "login": login,
                "password": password,
                "is_service_account": False,
                "active": True,
                "lang": "en_US",
            }
        )
        self.env.cr.execute(  # audit-ignore-sql: # Tested by [@ANCHOR: zero_sudo:COMM_test_web_login_interceptor] # fmt: skip
            "UPDATE res_users SET is_service_account = True WHERE id = %s", (user.id,)
        )
        # MANDATORY: Commit so the HTTP worker thread can see the new user.
        # RealTransactionCase will handle the cleanup in tearDown.
        self.env.cr.commit()
        self.addCleanup(self._forget_login_throttle, login)

        # 2. Attempt login via POST to /web/login
        # We fetch the login page first to get a session and CSRF token
        response = self.url_open("/web/login")
        csrf_token = ""

        match = re.search(r'name="csrf_token"\s+value="([^"]+)"', response.text)
        if match:
            csrf_token = match.group(1)

        response = self.url_open(
            "/web/login",
            data={# fmt: skip
                "login": login,
                "password": password,
                "csrf_token": csrf_token,
            },
            allow_redirects=False,
        )

        # 3. Check if we were redirected to login with error
        # A 303 redirect means the interceptor triggered and called request.redirect
        self.assertEqual(
            response.status_code,
            303,
            msg="[!] DIAGNOSTIC FOR AI: Expected 303 redirect from login interceptor.",
        )
        self.assertIn(
            "error=access_denied_service",
            response.headers.get("Location", ""),
            msg="[!] DIAGNOSTIC FOR AI: Expected error parameter 'access_denied_service' missing in redirect Location header.",
        )

        # 4. Verify security log entry
        # RealTransactionCase: the log entry was created by the HTTP
        # worker's own connection -- commit() (not just invalidate_all(),
        # which only clears the ORM cache) is what lets this cursor see
        # it in a fresh transaction.
        self.env.cr.commit()
        self.env.invalidate_all()
        log_entry = self.env["zero_sudo.security.log"].search(
            [("user_id", "=", user.id), ("reason", "=", "service_account_blocked")],
            limit=1,
        )
        self.assertTrue(
            log_entry,
            msg="[!] DIAGNOSTIC FOR AI: Security log entry was not created for blocked login.",
        )

    # Tests [@ANCHOR: zero_sudo_ir_http_ir_http]
    def test_02_service_account_session_blocked_from_interactive_web_ui(self):
        # Tests [@ANCHOR: zero_sudo:ir_http_authenticate]
        """The /web/login form interceptor above blocks a service account
        from ever obtaining a session that way -- but _authenticate() is
        the deeper, request-dispatch-level guard for a service account
        that already HAS a session by some other means (this test forges
        one directly via self.authenticate(), the same way a stolen or
        otherwise-issued session cookie would), catching any real request
        to an ordinary web page, not just the login form itself."""
        login = "test_service_session_block"
        password = "test_password"
        user = self.env["res.users"].create(
            {
                "name": "Test Service Session Block",
                "login": login,
                "password": password,
                "is_service_account": False,
                "active": True,
                "lang": "en_US",
            }
        )
        self.env.cr.execute(  # audit-ignore-sql: # Tested by [@ANCHOR: zero_sudo:ir_http_authenticate] # fmt: skip
            "UPDATE res_users SET is_service_account = True WHERE id = %s", (user.id,)
        )
        self.env.cr.commit()

        self.authenticate(login, password)
        response = self.url_open("/odoo", allow_redirects=False)
        # AccessError raised from _authenticate() is mapped to a real 403
        # Forbidden by Odoo's own request-dispatch error handling (not the
        # generic 500 an uncaught exception elsewhere would produce).
        self.assertEqual(
            response.status_code,
            403,
            "[!] DIAGNOSTIC FOR AI: a service account session hitting an "
            "ordinary web route must be rejected by _authenticate()'s own "
            "AccessError, not served like a normal user's session.",
        )

    def test_03_json_session_authenticate_blocks_service_account(self):
        # Tests [@ANCHOR: zero_sudo:COMM_json_session_authenticate_interceptor]
        """/web/login (test_01 above) is NOT the only real session-establishing
        login endpoint -- Odoo's own web client (and any third-party JSON
        client) actually logs in via /web/session/authenticate, a separate
        JSON-RPC route this module never covered. Because ir_http.py's
        _authenticate() dispatch guard (test_02 above) only ever sees
        request.session.uid as it stood BEFORE the CURRENT request's own
        login logic runs, it cannot catch a service account authenticating
        on this exact request either -- without the interceptor, this endpoint
        would return a real, live session_info() payload (uid, name,
        allowed companies, etc.) straight to the caller for a service
        account's own credentials, with no audit trail at all, exactly the
        interactive-web-UI access this module exists to deny."""
        login = "test_service_json_session_block"
        password = "test_password"
        user = self.env["res.users"].create(
            {
                "name": "Test Service JSON Session Block",
                "login": login,
                "password": password,
                "is_service_account": False,
                "active": True,
                "lang": "en_US",
            }
        )
        self.env.cr.execute(  # audit-ignore-sql: # Tested by [@ANCHOR: zero_sudo:COMM_json_session_authenticate_interceptor] # fmt: skip
            "UPDATE res_users SET is_service_account = True WHERE id = %s", (user.id,)
        )
        self.env.cr.commit()
        self.addCleanup(self._forget_login_throttle, login)

        # NOTE: this asserts a plain, non-error RETURN VALUE
        # (`{"uid": None}`), NOT a raised exception -- a second, real bug
        # found and fixed the same day: `retrying()` (odoo/service/model.py)
        # only commits the transaction when the dispatched function returns
        # normally; an exception takes its `except Exception: ...; raise`
        # branch instead, which never commits, and `_serve_db()`'s own
        # `finally: cr.close()` then rolls back. Raising from here would
        # have silently discarded the very security-log row this test
        # asserts below. Returning `{"uid": None}` mirrors Odoo core's own
        # real precedent in this exact function (the MFA-mismatch branch a
        # few lines up in `super().authenticate()`) for "don't complete
        # this login" without raising.
        result = self.make_jsonrpc_request(
            "/web/session/authenticate",
            {"db": self.env.cr.dbname, "login": login, "password": password},
        )
        self.assertEqual(
            result,
            {"uid": None},
            msg="[!] DIAGNOSTIC FOR AI: /web/session/authenticate must reject "
            "a service account's credentials with a plain denial, instead "
            "of returning a live session_info() payload.",
        )

        self.env.cr.commit()
        self.env.invalidate_all()
        log_entry = self.env["zero_sudo.security.log"].search(
            [("user_id", "=", user.id), ("reason", "=", "service_account_blocked")],
            limit=1,
        )
        self.assertTrue(
            log_entry,
            msg="[!] DIAGNOSTIC FOR AI: Security log entry was not created for "
            "the blocked /web/session/authenticate attempt.",
        )

    def test_04_json_session_authenticate_wrong_password_writes_no_log_row(self):
        # Tests [@ANCHOR: zero_sudo:COMM_json_session_authenticate_interceptor]
        """`/web/session/authenticate` is `auth="none"`. An interceptor
        pre-`super()` branch that short-circuited on a LOGIN match alone (the
        password never examined) would create a COMMITTED
        `zero_sudo.security.log` row and return `{"uid": None}`. Every service-account login in this project is
        declared in public XML in this same repository, so any anonymous
        caller could name one and drive unlimited audit rows into the
        production database, unthrottled (returning before `super()` also
        skips `res.users._assert_can_auth`'s per-IP login cooldown) and
        retained forever (nothing purges `zero_sudo.security.log`). It would
        also destroy the row's meaning: a real credential compromise would be
        indistinguishable from a background scan.

        This asserts the discriminating half: a service-account login with a
        WRONG password must fail with core's own AccessDenied and leave NO
        log row behind. `test_03` above asserts the other half -- a CORRECT
        password still gets the denial AND the audit row -- so the pair fails
        if either the check or the logging regresses.
        """
        login = "test_service_json_wrong_password"
        user = self.env["res.users"].create(
            {
                "name": "Test Service JSON Wrong Password",
                "login": login,
                "password": "the_real_password",
                "is_service_account": False,
                "active": True,
                "lang": "en_US",
            }
        )
        self.env.cr.execute(  # audit-ignore-sql: # Tested by [@ANCHOR: zero_sudo:COMM_json_session_authenticate_interceptor] # fmt: skip
            "UPDATE res_users SET is_service_account = True WHERE id = %s", (user.id,)
        )
        self.env.cr.commit()
        self.addCleanup(self._forget_login_throttle, login)

        with self.assertRaises(
            JsonRpcException,
            msg="[!] DIAGNOSTIC FOR AI: a service-account login with the WRONG "
            "password must fail with core's own AccessDenied, not be accepted "
            "as a blockable login attempt -- this route is auth='none', so "
            "anything it does before verifying the credential is something an "
            "anonymous caller can drive at will.",
        ):
            self.make_jsonrpc_request(
                "/web/session/authenticate",
                {
                    "db": self.env.cr.dbname,
                    "login": login,
                    "password": "definitely_not_the_real_password",
                },
            )

        self.env.cr.commit()
        self.env.invalidate_all()
        self.assertFalse(
            self.env["zero_sudo.security.log"].search(
                [("user_id", "=", user.id)], limit=1
            ),
            msg="[!] DIAGNOSTIC FOR AI: an unauthenticated caller who merely "
            "NAMED a service account (those logins are public XML in this "
            "repo) must not be able to write a committed security-log row. "
            "A `service_account_blocked` row has to keep meaning 'someone "
            "actually held this account's credentials'.",
        )

    def test_05_blocked_login_records_the_real_client_ip_not_the_tunnel_peer(self):
        # Tests [@ANCHOR: zero_sudo:COMM_json_session_authenticate_interceptor]
        # ---
        # Tests [@ANCHOR: zero_sudo:COMM_web_login_interceptor]
        """Both interceptors must record the real client IP, not
        `request.httprequest.remote_addr`, as the audit log's `ip_address`.
        This deployment is Cloudflare-Tunnel-only with
        cloudflared on the same host as the Odoo HTTP server, so the real
        transport peer of every external request is loopback -- `remote_addr`
        would record `127.0.0.1` for every attacker, and the one audit log this
        module maintains could not answer the only question it exists to
        answer. `zero_sudo.security.utils._get_trusted_client_ip()` (already
        instantiated on the line above each of these `create()` calls) resolves
        this correctly.

        Discriminating: the request below comes from loopback (the test
        client IS local), so code using `remote_addr` would record `127.0.0.1` and
        this assertion would fail.
        """
        login = "test_service_json_client_ip"
        password = "test_password"
        user = self.env["res.users"].create(
            {
                "name": "Test Service JSON Client IP",
                "login": login,
                "password": password,
                "is_service_account": False,
                "active": True,
                "lang": "en_US",
            }
        )
        self.env.cr.execute(  # audit-ignore-sql: # Tested by [@ANCHOR: zero_sudo:COMM_json_session_authenticate_interceptor] # fmt: skip
            "UPDATE res_users SET is_service_account = True WHERE id = %s", (user.id,)
        )
        self.env.cr.commit()
        self.addCleanup(self._forget_login_throttle, login)

        self.make_jsonrpc_request(
            "/web/session/authenticate",
            {"db": self.env.cr.dbname, "login": login, "password": password},
            headers={"CF-Connecting-IP": "203.0.113.77"},
        )

        self.env.cr.commit()
        self.env.invalidate_all()
        log_entry = self.env["zero_sudo.security.log"].search(
            [("user_id", "=", user.id), ("reason", "=", "service_account_blocked")],
            limit=1,
        )
        self.assertTrue(log_entry, "[!] DIAGNOSTIC FOR AI: no audit row written.")
        self.assertEqual(
            log_entry.ip_address,
            "203.0.113.77",
            msg="[!] DIAGNOSTIC FOR AI: the audit row must record the real "
            "client IP resolved by _get_trusted_client_ip(), not the "
            "Cloudflare Tunnel's own loopback peer address.",
        )

    def test_06_json_session_authenticate_lets_an_ordinary_member_in_and_writes_no_block_row(self):
        # Tests [@ANCHOR: zero_sudo:COMM_json_session_authenticate_interceptor]
        """The interceptor must deny service accounts only. An ordinary member with the right
        password gets the normal session payload (a uid), and no `service_account_blocked` row."""
        login = "test_ordinary_json_session_login"
        password = "test_password"
        user = self.env["res.users"].create(
            {"name": "Test Ordinary JSON Login", "login": login, "password": password,
             "active": True, "lang": "en_US"}
        )
        self.env.cr.commit()
        self.addCleanup(self._forget_login_throttle, login)

        result = self.make_jsonrpc_request(
            "/web/session/authenticate",
            {"db": self.env.cr.dbname, "login": login, "password": password},
        )
        self.assertEqual(result.get("uid"), user.id)

        self.env.cr.commit()
        self.env.invalidate_all()
        self.assertFalse(
            self.env["zero_sudo.security.log"].search(
                [("user_id", "=", user.id), ("reason", "=", "service_account_blocked")], limit=1
            )
        )

    def test_07_json_session_authenticate_refuses_non_text_and_nul_params_as_a_bad_request(self):
        # Tests [@ANCHOR: zero_sudo:COMM_json_session_authenticate_interceptor]
        """Public-endpoint fuzz 2026-12-03: a JSON list as `login` reached the SQL lookup as an ARRAY and failed inside
        PostgreSQL (psycopg2 IndeterminateDatatype), a NUL byte in `login` was refused by the driver. Both are a
        malformed request: a BadRequest answer naming no database error, never a server exception."""
        for login in (["a", None, [[]]], {"a": 1}, 5, True, "a\x00b", "\ud800"):
            with self.assertRaises(JsonRpcException, msg=repr(login)) as caught:
                self.make_jsonrpc_request(
                    "/web/session/authenticate",
                    {"db": self.env.cr.dbname, "login": login, "password": "x"},
                )
            self.assertIn("BadRequest", str(caught.exception), repr(login))
