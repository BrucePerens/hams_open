# -*- coding: utf-8 -*-
# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
import re
import urllib.parse

from odoo import api, models, tools
from odoo.addons.base.models.ir_http import SignedIntConverter
from odoo.http import request
from odoo.service import security
from werkzeug.exceptions import BadRequest, NotFound
from werkzeug.routing import ValidationError

ROUTE_INT_LIMIT = 2**31


# [@ANCHOR: hams_base:bounded_int_converter]
class BoundedIntConverter(SignedIntConverter):
    """The ``<int:x>`` route converter, refusing a number a database id cannot be (a clean 404, not a SQL error)."""

    # [@ANCHOR: hams_base:bounded_int_converter_init]
    # Verified by [@ANCHOR: test_03_a_route_can_raise_the_limit]
    def __init__(self, map, fixed_digits=0, min=-ROUTE_INT_LIMIT + 1, max=ROUTE_INT_LIMIT - 1, signed=True):
        super().__init__(map, fixed_digits=fixed_digits, min=min, max=max, signed=signed)

    # [@ANCHOR: hams_base:bounded_int_converter_to_python]
    # Verified by [@ANCHOR: test_04_a_number_past_the_python_digit_limit_is_a_404_not_an_error]
    def to_python(self, value):
        """As core's, but a number of more than 4300 digits (Python's int() string limit raises ValueError for it, which was a 500)
        does not match the route either."""
        try:
            return super().to_python(value)
        except ValueError as error:
            raise ValidationError() from error


# [@ANCHOR: hams_base_ir_http_ir_http]
class IrHttp(models.AbstractModel):
    _inherit = "ir.http"

    @classmethod
    def _get_converters(cls):
        # [@ANCHOR: hams_base:bounded_int_converters]
        return {**super()._get_converters(), "int": BoundedIntConverter}

    @classmethod
    def _unslug(cls, value):
        # [@ANCHOR: hams_base:unslug_digit_limit]
        # Verified by [@ANCHOR: test_05_unslug_of_thousands_of_digits_is_not_an_error]
        """Core's ``_unslug``, but a trailing number of more than 4300 digits (``int()`` raises ValueError) is "no id". The website
        menu (``_unslug_url``) runs it on the last segment of the requested URL while rendering the 404 page, so a 5000-digit
        id in a URL turned the 404 into a 500."""
        try:
            return super()._unslug(value)
        except ValueError:
            return None, None

    @classmethod
    def _match(cls, path):
        # [@ANCHOR: hams_base_validate_session_before_website_match]
        """Validate the session before website's URL matching reads records with it.

        Odoo core's ``Request._serve_db`` builds ``request.env`` from the raw,
        unvalidated ``session.uid`` and then calls ``ir.http._match``; the
        session is only checked (and a dead one logged out) later, in
        ``_authenticate_explicit``. website/http_routing's ``_match`` reads
        ``website`` and ``res.lang`` records in that window, under the
        unvalidated uid, and http_routing's "temporarily grant the public
        user" step is skipped because ``session.uid`` is set. A session whose
        user has since been deleted therefore fails the ACL check there
        (``Access Denied by ACLs ... uid: <deleted id>, model: website``) and
        the visitor gets a bare 403 on every frontend page, instead of being
        logged out and served as the public user. Seen on hams.com production
        as repeated hits for a nonexistent ``uid: 99``.

        This runs the same check ``_authenticate_explicit`` runs, earlier.
        ``request`` is deliberately not passed to ``check_session``: the
        cursor is still read-only here, and ``_authenticate_explicit`` records
        the device log for a valid session afterwards as usual. The later
        call is an ormcache hit on ``_compute_session_token``.
        """
        if request and request.session.uid is not None:
            if not security.check_session(request.session, request.env):
                request.session.logout(keep_db=True)
                request.env = api.Environment(
                    request.env.cr, None, request.session.context
                )
        return super()._match(path)

    @classmethod
    def _pre_dispatch(cls, rule, args):
        # [@ANCHOR: hams_base:slug_of_missing_record_is_404]
        # Verified by [@ANCHOR: hams_base:test_slug_of_missing_record_is_404]
        """``/event/0`` (any ``<model(...):x>`` route given id 0) is a 404, not a 500.

        The converter turns ``0`` into an empty record, and http_routing's canonical-URL redirect then slugs it:
        ``ValueError: Cannot slug non-existent record``. There is no such record, so the answer is the same 404
        as for any other missing id."""
        try:
            return super()._pre_dispatch(rule, args)
        except ValueError as error:
            if str(error).startswith("Cannot slug non-existent record"):
                raise NotFound() from error
            raise

    @classmethod
    def _dispatch(cls, endpoint):
        # [@ANCHOR: hams_base:refuse_nul_in_request_params]
        """Answer 400 to a request with a NUL character or a lone UTF-16 surrogate in any parameter.

        PostgreSQL cannot hold a NUL in a string, so a search box or form field that reaches the database with ``%00``
        in it (``/classifieds?search=a%00b``, a JSON string ``"\\u0000"``) fails with "A string literal cannot contain NUL
        (0x00) characters": a 500 and an exception ticket. A JSON string ``"\\ud800"`` decodes to a lone surrogate, which
        psycopg2 (and ``str.encode``) cannot encode: the same 500. No page of this site has a use for either, so the
        request is refused once, here, for every route. Uploaded files are not text and are not looked at.
        """
        if _has_nul(request.params):
            raise BadRequest("A NUL character or a lone surrogate is not allowed in a request.")
        return super()._dispatch(endpoint)

    @classmethod
    def _serve_fallback(cls):
        # [@ANCHOR: hams_base:fallback_unstorable_path]
        """Answer a clean 404 for a path no stored page or attachment can have.

        When no controller matches, core looks the path up in ir.attachment and website.page. PostgreSQL cannot hold a NUL
        in a string (``/x/%00``: "A string literal cannot contain NUL"), and the page lookup is a LIKE, which fails on a
        path that ends in a backslash (``/%5c``: "LIKE pattern must not end with escape character"). Each was a 500 and
        an exception ticket on every unmatched route. No stored URL holds either, so the lookup is skipped.
        """
        path = request.httprequest.path
        if _has_nul(path) or path.endswith("\\"):
            return None
        return super()._serve_fallback()

    @classmethod
    def _url_localized(
        cls,
        url=None,
        lang_code=None,
        canonical_domain=None,
        prefetch_langs=False,
        force_default_lang=False,
    ):
        # [@ANCHOR: hams_base:canonical_url_survives_dot_segments]
        # Verified by [@ANCHOR: hams_base:test_canonical_url_survives_dot_segments]
        """Never let a hostile request path break the page that answers it.

        The website's 404 and error pages put a canonical ``<link>`` in their layout, built from the
        raw request path by this method. Odoo's ``tools.urls.urljoin`` refuses a path with a ``.`` or
        ``..`` segment (also percent-encoded, ``%2e%2e``) or bytes that are not UTF-8 by raising
        ``ValueError``. A scanner probing ``/foo/../x`` or ``/.//`` therefore turned a plain 404 into a
        server error, an unhandled-exception ticket, and a second traceback from the error page itself
        ("Couldn't render a template for http status 404"). Seen on hams.com production as hundreds of
        ``ValueError: Dot segments are not allowed`` a day.

        A canonical URL for such a path has no honest value, so the site root is used: the page is
        still a 404 and a crawler is told nothing wrong about any real page. Only the canonical
        (absolute) form can raise, so the relative form is left alone.
        """
        try:
            return super()._url_localized(
                url=url,
                lang_code=lang_code,
                canonical_domain=canonical_domain,
                prefetch_langs=prefetch_langs,
                force_default_lang=force_default_lang,
            )
        except ValueError:
            if not canonical_domain or not isinstance(canonical_domain, str):
                raise
            return tools.urls.urljoin(canonical_domain, "/")

    @classmethod
    def _is_multilang_url(cls, local_url, lang_url_codes=None):
        # [@ANCHOR: hams_base:is_multilang_url_short_path]
        # Verified by [@ANCHOR: hams_base:test_url_for_survives_dot_segments]
        """False for a URL with no ``/`` (a dot-segment path such as ``/%2e%2e`` joins to ``""``).

        Odoo's ``http_routing`` does ``local_url.split("/")[1]`` unguarded; with two or more frontend languages every
        ``url_for`` of such a path raised IndexError, a 500 on any route. Fixed here once for all callers.
        """
        if "/" not in (local_url or ""):
            return False
        return super()._is_multilang_url(local_url, lang_url_codes)

    @classmethod
    def _url_for(cls, url_from, lang_code=None):
        # [@ANCHOR: hams_base:url_for_survives_dot_segments]
        # Verified by [@ANCHOR: hams_base:test_url_for_survives_dot_segments]
        """The site root for a local URL that still holds a dot segment after Odoo has tidied it.

        ``website.seo.metadata._default_website_meta`` (the ``og:url`` of every page that has a
        ``main_object``, including the 404 page) does ``url_join(domain, _url_for(request.httprequest.path))``.
        ``url_join`` raises ``ValueError("Dot segments are not allowed")``, also for a segment that only becomes
        ``..`` after percent-decoding. ``_url_for`` resolves a plain ``/a/../b`` itself but leaves a double-encoded
        ``/@fs/%2e%2e/x`` (the request path is decoded once, so ``%252e%252e`` arrives as ``%2e%2e``) alone, so a
        scanner's probe made the 404 page, and then the generic error page, raise: a 500 and an exception ticket
        (ticket 74, ``/@fs/.../self/environ``). ``_url_localized`` (above) covers the
        canonical ``<link>``; this covers the OpenGraph URL. A local URL with a dot segment has no honest value,
        so it becomes the site root; absolute URLs are left alone.
        """
        url = super()._url_for(url_from, lang_code=lang_code)
        if isinstance(url, str) and url.startswith("/") and not url.startswith("//") and _has_dot_segment(urllib.parse.urlsplit(url).path):
            return "/"
        return url


# [@ANCHOR: hams_base:has_dot_segment]
def _has_dot_segment(path):
    """True for a path ``tools.urls.urljoin`` would refuse: a ``.`` or ``..`` segment, also percent-encoded, or
    bytes that are not UTF-8."""
    try:
        decoded = urllib.parse.unquote(path, errors="strict")
    except UnicodeDecodeError:
        return True
    return any(segment in (".", "..") for segment in decoded.split("/"))


_UNSTORABLE_TEXT = re.compile("[\x00\ud800-\udfff]")


# [@ANCHOR: hams_base:has_nul]
def _has_nul(value):
    """True when a string anywhere in ``value`` (nested dicts, lists and tuples; dict keys too) holds a NUL character or a lone
    surrogate (a pair of JSON ``\\ud83d\\ude00`` escapes decodes to one real character and is fine).
    Walks with a list, not recursion, so a deeply nested body cannot raise RecursionError."""
    pending = [value]
    while pending:
        item = pending.pop()
        if isinstance(item, str):
            if _UNSTORABLE_TEXT.search(item):
                return True
        elif isinstance(item, dict):
            pending.extend(item.keys())
            pending.extend(item.values())
        elif isinstance(item, (list, tuple)):
            pending.extend(item)
    return False
