import psycopg2
# -*- coding: utf-8 -*-
# Copyright © Bruce Perens K6BP. SPDX-License-Identifier: AGPL-3.0-or-later
import os
import redis
import logging
import re
import json
from lxml import etree
from odoo import models, fields, api, _
from odoo.exceptions import ValidationError, AccessError
from odoo.addons.distributed_redis_cache.redis_cache import distributed_cache
from odoo.addons.zero_sudo.css_sanitizer import sanitize_stylesheet, sanitize_style_attribute
from odoo.addons.zero_sudo.svg_sanitizer import sanitize_xml_svgs
from odoo.addons.distributed_redis_cache.redis_pool import REDIS_PASS_DEFAULT, REDIS_USERNAME_DEFAULT

_logger = logging.getLogger(__name__)

REDIS_HOST = os.environ.get("REDIS_HOST", "redis")
REDIS_PORT = int(os.environ.get("REDIS_PORT", "6379"))
# Same credentials as distributed_redis_cache's shared pool (REDIS_USERNAME/REDIS_PASSWORD from
# redis.env); production Redis refuses unauthenticated clients since 2026-10-03.
redis_pool = redis.ConnectionPool(
    host=REDIS_HOST,
    port=REDIS_PORT,
    username=REDIS_USERNAME_DEFAULT,
    password=REDIS_PASS_DEFAULT,
    db=0,
    decode_responses=True,
    socket_timeout=1.0,
    socket_connect_timeout=1.0,
)
redis_client = redis.Redis(connection_pool=redis_pool)


# [@ANCHOR: user_websites:fn_page_remove_keeping_tail]
def _remove_keeping_tail(element):
    """Remove `element` from its parent without losing the text that follows it."""
    parent = element.getparent()
    if parent is None:
        return
    tail = element.tail
    if tail:
        previous = element.getprevious()
        if previous is None:
            parent.text = (parent.text or "") + tail
        else:
            previous.tail = (previous.tail or "") + tail
    parent.remove(element)


# [@ANCHOR: user_websites_website_page_website_page]
class WebsitePage(models.Model):
    _name = "website.page"
    name = fields.Char(string="Name", default=lambda self: self._description)
    _inherit = ["website.page", "user_websites.owned.mixin"]

    view_count = fields.Integer(
        string="View Count", default=0, help="Privacy-friendly tracking of page views."
    )

    deleted_original_url = fields.Char(
        string="Address Before Deletion",
        copy=False,
        help="Set when the owner deletes the page: the page is moved to a private address under the "
        "site so its old address can be used again, and restored to this one when possible.",
    )

    _url_website_uniq = models.Constraint("UNIQUE(url, website_id)", "The page URL must be unique per website!")

    # [@ANCHOR: website_page_serve_page_view_counter]
    def _serve_page(self):
        # # Verified by [@ANCHOR: test_privacy_friendly_view_counter]
        response = super()._serve_page()
        try:
            if not self.env.user._is_admin():
                db_name = self.env.cr.dbname
                redis_client.incr(f"views:{db_name}:page:{self.id}")
        # A Redis connection
        # failure/timeout from `redis_client.incr()` raises
        # `redis.exceptions.RedisError` (e.g. `ConnectionError`), never
        # `KeyError`/`ValueError` -- this file's own
        # `_flush_redis_view_counters()` already catches
        # `redis.exceptions.RedisError` correctly for the equivalent Redis
        # call a few hundred lines down, so the two were inconsistent with
        # each other. With a too-narrow catch, a Redis outage would mean
        # every non-admin page view raising uncaught out of `_serve_page()`,
        # turning an optional, "privacy-friendly" view counter into a hard
        # 500 for every real visitor whenever Redis was unreachable.
        except (KeyError, ValueError, redis.exceptions.RedisError):  # audit-ignore-catch-all
            _logger.warning("Redis view counter increment failed")
        return response

    # [@ANCHOR: user_websites:page_search_result_name]
    # Verified by [@ANCHOR: user_websites:test_page_search_result_name]
    def _search_render_results(self, fetch_fields, mapping, icon, limit):
        """Every site-search result of a page has a text name.

        ``name`` is this model's own column (see ``create``) and is not required, so it can be empty. Stock
        ``/website/snippet/autocomplete`` sorts the mixed results by ``name`` and raises TypeError on the False
        that ``read()`` returns for it (exception ticket 261)."""
        results_data = super()._search_render_results(fetch_fields, mapping, icon, limit)
        for page, data in zip(self, results_data):
            if "name" in data and not data["name"]:
                data["name"] = page.view_id.name or page.url
        return results_data

    # [@ANCHOR: user_websites:COMM_page_invalidate_cloudflare_cache]
    def _invalidate_cloudflare_cache(self):
        """Soft-dependency hook to purge the global Cache-Tag at the edge."""
        # `cloudflare` is a hard
        # `depends` entry in this module's own __manifest__.py, so
        # `self.env["cloudflare.purge.queue"]` always resolves, so a
        # `purge_queue = self.env["cloudflare.purge.queue"]` /
        # `if purge_queue:` gate would not check "is this model
        # registered", it would check "is this bare, freshly-instantiated,
        # zero-id recordset non-empty" (`bool(recordset)` is
        # `bool(self._ids)` per odoo/orm/models.py's own `__bool__`), which
        # is ALWAYS False for `self.env["any.model"]` with no search/browse
        # applied. The whole cache-purge body below would therefore be
        # unconditionally dead code: no website.page create/write/unlink
        # would ever actually purge the Cloudflare edge cache, so an
        # unpublished/deleted/edited page could keep serving its stale,
        # previously-cached content from the CDN edge indefinitely. (Commit
        # be741fa9 already noted this gate as a no-op; the gate is therefore
        # not kept.) See the `create`/`write`/`unlink` claims for
        # confirmation that `cloudflare.user_cloudflare_purge` (the service
        # account referenced below) and `enqueue_tags()` (a same-transaction
        # DB insert into `cloudflare.purge.queue`, not an external HTTP
        # call -- safe to fire unconditionally here) both exist and match
        # this call's own usage.
        # Enforce strict architectural schema. Do not mask missing dependencies.

        # ADR 0078: Pre-fetch related fields to prevent N+1 queries in the loop
        self.mapped("owner_user_id.website_slug")
        self.mapped("user_websites_group_id.website_slug")

        # Group tags per website so a purge from a context with no
        # `request.website` (back-office JSON-RPC, cron) still targets the
        # post's own website's zone rather than guessing.
        tags_by_website = {}
        urls_by_website = {}
        for rec in self:
            slug = (
                rec.owner_user_id.website_slug
                or rec.user_websites_group_id.website_slug
            )
            wid = rec.website_id.id or None
            if slug:
                tags_by_website.setdefault(wid, set()).add(f"site-{slug}")
            elif rec.url:
                # A tenant site's page has no owner and so no site-<slug> tag: purge its URL.
                urls_by_website.setdefault(wid, set()).add(rec.url)
        if not tags_by_website and not urls_by_website:
            return
        # A failure to enqueue an edge purge must never fail the user's own
        # create/write/unlink (helpdesk ticket 70). The savepoint keeps a DB
        # error here from poisoning the caller's transaction.
        try:
            svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
                "cloudflare.user_cloudflare_purge"
            )
            queue = self.env["cloudflare.purge.queue"].with_user(svc_uid)
            with self.env.cr.savepoint():
                for wid, tags in tags_by_website.items():
                    queue.enqueue_tags(sorted(tags), website_id=wid)
                for wid, urls in urls_by_website.items():
                    queue.enqueue_urls(sorted(urls), website_id=wid)
        except AccessError:
            _logger.debug("Cloudflare purge access denied")
        except Exception:  # audit-ignore-catch-all: # Tested by [@ANCHOR: user_websites:test_cloudflare_purge_failsafe]
            _logger.warning(
                "Cloudflare purge enqueue failed for website.page %s; the edge "
                "copy stays until its TTL expires.",
                self.ids,
                exc_info=True,
            )

    @api.model
    def _sanitize_user_arch(self, arch_content):
        # [@ANCHOR: website_page_sanitize_arch]

        # # Verified by [@ANCHOR: test_website_page_sanitize_arch]
        # # Verified by [@ANCHOR: test_website_page_sanitize_arch_bare_env_bypass]
        if not arch_content:
            return arch_content, False
        try:
            parser = etree.XMLParser(recover=True)
            root = etree.fromstring(f"<root>{arch_content}</root>", parser=parser)

            was_modified = False

            # [@ANCHOR: user_websites:page_arch_svg_allowlist]
            # Verified by [@ANCHOR: test_user_arch_svg_allowlist]
            # Inline SVG is the one place a page can run script or fetch from elsewhere
            # without a <script> tag: <set>/<animate> that rewrite an href to javascript:,
            # <style> with @import, <foreignObject> carrying HTML, <use> of a data: URI,
            # on* handlers. This sanitizer never called html_sanitize(), so none of that was
            # touched. Every <svg> block (any namespace spelling, see sanitize_xml_svgs) is
            # rebuilt from zero_sudo's strict allowlist, which also drops every t-* QWeb
            # attribute and every <t> element inside it, or is removed if it cannot be
            # validated. Runs first, so nothing below sees an svg subtree.
            if sanitize_xml_svgs(root):
                was_modified = True

            # An element still carrying a namespace prefix nobody declared (<svg:script>,
            # <x:use>) is not valid XML for the arch parser and is never a legitimate tag.
            for elem in [
                e for e in root.iter() if isinstance(e.tag, str) and ":" in e.tag
            ]:
                _remove_keeping_tail(elem)
                was_modified = True

            # Strip script, iframe, object, embed entirely. Adversarial
            # security review, 2026-09-03: <base> added -- it rewrites how
            # every later relative URL/form-action on the whole rendered
            # page resolves, letting a page owner silently redirect the
            # site's own relative links/assets to an attacker-controlled
            # origin with no <script> tag involved at all, exactly the
            # class of script-free bypass this strip list otherwise
            # defends against.
            # Case-insensitive: the arch is serialised back to markup that the browser's HTML
            # parser reads, where <ScRiPt> is a script; an XML-case-sensitive match missed it.
            strip_tags = {"script", "iframe", "object", "embed", "base"}
            for elem in [
                e
                for e in root.iter()
                if isinstance(e.tag, str)
                and e.tag.rpartition("}")[2].lower() in strip_tags
            ]:
                _remove_keeping_tail(elem)
                was_modified = True

            # [@ANCHOR: user_websites:page_arch_style_link_filter]
            # Verified by [@ANCHOR: test_user_arch_style_link_filter]
            # <link> is removed on every page, whatever its rel: a stylesheet or prefetch
            # link makes every visitor's browser fetch from a host the member chose, and a
            # remote stylesheet is also the one place a member could swap the page's look
            # after review. <style> is kept, but its text is rebuilt rule by rule from
            # zero_sudo's stylesheet filter (no url() except #fragment, no @import, no
            # position fixed/sticky; see css_sanitizer.py for the exfiltration and overlay
            # reasons). Neither counts as an injection attempt (no strike): a page that
            # linked a font or used a fixed header is not an attack, so the removal is
            # logged and the page saved without it. Runs after the svg rebuild, so an svg's
            # own (already dropped) style never reaches here.
            for elem in [
                e
                for e in root.iter()
                if isinstance(e.tag, str)
                and e.tag.rpartition("}")[2].lower() in ("link", "style")
            ]:
                if elem.tag.rpartition("}")[2].lower() == "link":
                    _logger.info("member page arch: <link> element removed")
                    _remove_keeping_tail(elem)
                    continue
                source = "".join(elem.itertext())
                cleaned_css, css_dropped = sanitize_stylesheet(source)
                if css_dropped:
                    _logger.info("member page arch: <style> rules removed by the stylesheet filter")
                tail = elem.tail
                for attr in list(elem.attrib):
                    if attr.lower() != "media" or not re.fullmatch(
                        r"[A-Za-z0-9\s:,().\-/]{1,200}", elem.attrib[attr]
                    ):
                        del elem.attrib[attr]
                for child in list(elem):
                    elem.remove(child)
                elem.tail = tail
                if cleaned_css:
                    elem.text = cleaned_css
                else:
                    _remove_keeping_tail(elem)

            # [@ANCHOR: user_websites:page_arch_style_attribute_filter]
            # Verified by [@ANCHOR: test_user_arch_style_attribute_filter]
            # A style="..." attribute on any element gets the same declaration filter as a
            # <style> rule body (zero_sudo.css_sanitizer.sanitize_style_attribute): no url()
            # except #fragment, no image-set(), data:, expression, escapes, and position only
            # static/relative/absolute. Declarations are rewritten one by one; malformed CSS
            # drops the whole attribute; an attribute left empty is removed. The attribute name
            # is matched case-insensitively (the browser's HTML parser is). No strike, as for
            # <style>. svg subtrees were rebuilt above and carry only their own filtered style.
            for elem in root.iter():
                if not isinstance(elem.tag, str):
                    continue
                for attr in list(elem.attrib):
                    if attr.lower() != "style":
                        continue
                    cleaned_style, style_dropped = sanitize_style_attribute(elem.attrib[attr])
                    if style_dropped:
                        _logger.info("member page arch: style attribute declarations removed")
                    del elem.attrib[attr]
                    if cleaned_style:
                        elem.attrib["style"] = cleaned_style

            # Adversarial security review, 2026-09-03: a <meta
            # http-equiv="refresh" content="0;url=https://evil.example/">
            # is a real, script-free, one-tag automatic redirect of any
            # visitor to an attacker-chosen URL -- the "content" attribute
            # scheme check above only ever blocks javascript:/data:/
            # vbscript:, not an arbitrary external http(s) redirect target,
            # so this bypassed the sanitizer entirely. Strip http-equiv
            # specifically (not the whole <meta> tag, which has legitimate
            # uses like charset/viewport) whenever it's "refresh",
            # case-insensitively.
            for elem in [
                e
                for e in root.iter()
                if isinstance(e.tag, str) and e.tag.rpartition("}")[2].lower() == "meta"
            ]:
                # Attribute names are matched case-insensitively: the arch is XML (HTTP-EQUIV is another
                # attribute there) but the browser's HTML parser reads it as http-equiv.
                equiv_names = [n for n in elem.attrib if n.lower() == "http-equiv"]
                if any(elem.attrib[n].strip().lower() == "refresh" for n in equiv_names):
                    content_names = [n for n in elem.attrib if n.lower() == "content"]
                    blocked_content = ";".join(elem.attrib[n] for n in content_names)
                    for n in equiv_names + content_names:
                        del elem.attrib[n]
                    elem.attrib["data-blocked-http-equiv"] = "refresh"
                    elem.attrib["data-blocked-content"] = blocked_content
                    was_modified = True

            # Strip all QWeb execution, inline JS directives, and javascript URIs
            dangerous_prefixes = ("t-", "on")
            # [@ANCHOR: user_websites:page_arch_qweb_allowlist]
            # Member arch may carry exactly two QWeb directives: t-name (the template's
            # own name) and t-call with a literal naming one of MEMBER_CALLABLE_TEMPLATES.
            # Everything else (t-out, t-esc, t-set, t-foreach, t-if, t-options,
            # t-call-options, every t-att-*, t-attf-*) carries a Python expression the
            # server evaluates under the VIEWER's account, and a regex blacklist on that
            # expression text is not a safe boundary. A member page has no data of its
            # own to compute over, so none of them is needed. t-call with an arbitrary
            # name would render any installed template (backend views, mail templates)
            # under the viewer's account, hence the fixed list.
            MEMBER_CALLABLE_TEMPLATES = frozenset(
                {
                    "website.layout",
                    "user_websites.template_default_home",
                    "user_websites.report_violation_snippet",
                    "user_websites.report_violation_modal",
                }
            )
            T_NAME_RE = re.compile(r"^[A-Za-z0-9_.\-]{1,128}\Z")

            for elem in root.xpath("//*"):
                # An svg block was rebuilt from the allowlist above (that rebuild sets a
                # plain xmlns attribute, which this loop would count as a violation).
                if elem.tag.rpartition("}")[2].lower() == "svg" or any(
                    isinstance(a.tag, str) and a.tag.rpartition("}")[2].lower() == "svg"
                    for a in elem.iterancestors()
                ):
                    continue
                for attr in list(elem.attrib.keys()):
                    attr_lower = attr.lower()
                    # Prevent XML namespace bypasses
                    if attr_lower.startswith("xmlns") or ":" in attr_lower:
                        del elem.attrib[attr]
                        was_modified = True
                        continue
                    val = elem.attrib[attr]
                    # Block all dangerous URI schemes (data, vbscript, javascript)
                    # Browsers drop tab, newline and other control characters inside a URL
                    # scheme, so "java\tscript:" runs; strip them before matching.
                    if attr_lower in (
                        "href",
                        "src",
                        "content",
                        "formaction",
                        "action",
                        "poster",
                        "background",
                    ) and re.match(
                        r"^(javascript|data|vbscript):",
                        re.sub(r"[\x00-\x20\x7f]+", "", val),
                        re.IGNORECASE,
                    ):
                        del elem.attrib[attr]
                        elem.attrib[f"data-blocked-{attr}"] = val
                        was_modified = True
                    elif attr_lower.startswith(dangerous_prefixes):
                        # Case-insensitive match, exact value check; the attribute is
                        # kept only when it is one of the two permitted directives
                        # with a value that passes its own validation.
                        if (
                            attr == "t-name" and T_NAME_RE.match(val)
                        ) or (
                            attr == "t-call"
                            and val in MEMBER_CALLABLE_TEMPLATES
                        ):
                            continue
                        del elem.attrib[attr]
                        elem.attrib[f"data-blocked-{attr}"] = val
                        was_modified = True

            # [@ANCHOR: user_websites:page_arch_text_is_markup]
            # Verified by [@ANCHOR: test_user_arch_svg_allowlist]
            # QWeb writes a static text node into the page RAW, unescaped (ir_qweb.py,
            # _compile_directive_inner_content: `_append_text(el.text)`). A text node whose
            # value contains "<" is therefore live markup in the rendered page, however it was
            # spelled in the arch: `&lt;script&gt;` and `<![CDATA[<script>]]>` both parse to the
            # text "<script>" and came out as a real <script> element, with none of the
            # element checks above ever seeing it. Re-spell every "<" in text as the entity
            # "&lt;" (the node then holds the five characters, which the browser shows as "<").
            # A second pass finds no "<" left, so saving again changes nothing.
            # A comment or processing instruction has no markup of its own to check here (its text is
            # not rendered), but the text after it is a tail like any other and QWeb writes that raw too.
            for node in root.iter():
                if isinstance(node.tag, str) and node.text and "<" in node.text:
                    node.text = node.text.replace("<", "&lt;")
                if node.tail and "<" in node.tail:
                    node.tail = node.tail.replace("<", "&lt;")

            # Return inner HTML of root without the wrapper
            # Correctly handle text nodes and tail text to prevent data loss (Bug Fix)
            full_string = etree.tostring(root, encoding="unicode", method="xml")
            # Remove the <root> and </root> tags added for parsing
            start_tag_end = full_string.find(">") + 1
            end_tag_start = full_string.rfind("</root>")
            sanitized_content = full_string[start_tag_end:end_tag_start]

            return sanitized_content, was_modified
        except (KeyError, ValueError):  # audit-ignore-catch-all
            _logger.exception("Failed to sanitize user arch")
            return "<div>Sanitization Error</div>", True

    @api.model
    # [@ANCHOR: user_websites:COMM_trigger_malicious_arch_violation]
    def _trigger_malicious_arch_violation(self, vals, records=None):
        """Creates an automated violation report and issues a strike when malicious SSTI/XSS is stripped."""
        svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
            "user_websites.user_websites_service_account"
        )

        reporter_id = self.env.user.id
        for owner_id, group_id, url in self._malicious_arch_violation_targets(
            vals, records
        ):
            self._file_malicious_arch_report(
                svc_uid, owner_id, group_id, url or "/unknown-page", reporter_id
            )

    # [@ANCHOR: user_websites:fn_page_malicious_arch_violation_targets]
    def _malicious_arch_violation_targets(self, vals, records):
        """Return one (owner_id, group_id, url) per account to strike.

        Ownership given in ``vals`` wins and names a single target (unchanged
        single-record behaviour). Otherwise the ``records`` are grouped by
        their distinct (owner, group) and each gets ONE target keyed on its
        first affected page's URL, so a batch over many pages of one owner
        costs that owner one strike, and a multi-owner batch strikes each
        owner once instead of only ``records[0]``'s.
        """
        owner_id = vals.get("owner_user_id")
        group_id = vals.get("user_websites_group_id")
        if owner_id or group_id or not records:
            url = vals.get("url")
            if not url and records:
                url = records[0].url
            return [(owner_id, group_id, url)]
        targets = {}
        for rec in records:
            key = (rec.owner_user_id.id or False, rec.user_websites_group_id.id or False)
            if key not in targets:
                targets[key] = vals.get("url") or rec.url
        return [(o, g, u) for (o, g), u in targets.items()]

    # [@ANCHOR: user_websites:fn_page_file_malicious_arch_report]
    def _file_malicious_arch_report(
        self, svc_uid, owner_id, group_id, target_url, reporter_id
    ):
        existing = (
            self.env["content.violation.report"]
            .with_user(svc_uid)
            .search(
                [
                    ("target_url", "=", target_url),
                    ("reported_by_user_id", "=", reporter_id),
                ],
                limit=1,
            )
        )

        if existing:
            existing.with_user(svc_uid).action_take_action_and_strike()
        else:
            report = (
                self.env["content.violation.report"]
                .with_user(svc_uid)
                .create(
                    {
                        "target_url": target_url,
                        "description": "🚨 AUTOMATED SECURITY ALERT: The system detected and neutralized malicious code (SSTI/XSS) attempting to execute on this page. The attacker attempted to inject forbidden <script> tags, IFrames, or t-* QWeb evaluation directives. The payload was stripped, but the user account may be compromised or acting maliciously.",
                        "content_owner_id": owner_id,
                        "content_group_id": group_id,
                        "reported_by_user_id": reporter_id,
                    }
                )
            )
            # Immediately strike the offending account (fulfilling "at least the level of a content-rule violation")
            report.with_user(svc_uid).action_take_action_and_strike()

    @api.model
    @distributed_cache()
    # [@ANCHOR: user_websites:COMM_get_page_id_by_url]
    def _get_page_id_by_url(self, url, website_id, override_svc_uid=None):
        if not url:
            return False
        svc_uid = override_svc_uid or self.env[
            "zero_sudo.security.utils"
        ]._get_service_uid("user_websites.user_websites_service_account")
        page = self.with_user(svc_uid).search(
            [
                ("url", "=", url),
                ("website_published", "=", True),
                "|",
                ("website_id", "=", False),
                ("website_id", "=", website_id),
            ],
            limit=1,
        )
        if page:
            if page.owner_user_id and page.owner_user_id.is_suspended_from_websites:
                return False
            if (
                page.user_websites_group_id
                and page.user_websites_group_id.is_suspended_from_websites
            ):
                return False
            return page.id
        return False

    def _lock_quota_rows(self, ids, group=False):
        # [@ANCHOR: user_websites:page_quota_lock_rows]
        # Verified by [@ANCHOR: user_websites:test_page_quota_race]
        """Write (no value change) the owner rows before the quota count. Two simultaneous creates would
        otherwise both count N-1: each REPEATABLE READ snapshot predates the other's commit. Writing a row the
        other request changed since the snapshot fails with a serialization failure, and Odoo runs the request
        again (the same device as the image cap in owner_site)."""
        if group:
            self.env.cr.execute("UPDATE user_websites_group SET id = id WHERE id = ANY(%s)", (sorted(ids),))  # audit-ignore-sql: write-lock on the owners' own rows
        else:
            self.env.cr.execute("UPDATE res_users SET id = id WHERE id = ANY(%s)", (sorted(ids),))  # audit-ignore-sql: write-lock on the owners' own rows

    @api.model_create_multi
    # [@ANCHOR: website_page_create]
    def create(self, vals_list):
        # # Verified by [@ANCHOR: test_site_creation_performance_scaling]
        # # Verified by [@ANCHOR: test_member_page_key_cannot_shadow_stock_view]
        # -1. Restore stock website.page's "name defaults to the linked
        # view's own name" behavior. Stock website.page delegates `name`
        # to `view_id.name` via `_inherits`; this model (and the
        # ownership mixin it uses) redeclares `name` as a genuine local
        # field, which silences Odoo's automatic _inherits routing for
        # that one field specifically (see
        # docs/proposals/COMPLIANCE_PAGE_NAME_LOST_WITH_USER_WEBSITES.md
        # for the full, verified root-cause investigation). Without
        # this, a caller that omits `name` and only supplies `view_id`
        # -- exactly what stock's own delegation was designed to support
        # -- gets this model's own unrelated default (`self._description`,
        # i.e. literally "Page") instead of the linked view's real name.

        # # Verified by [@ANCHOR: test_website_page_name_backfills_from_view_id]
        if not (
            self.env.su
            or self.env.user.has_group("base.group_system")
            or self.env.user.has_group(
                "user_websites.group_user_websites_administrator"
            )
            or self.env.user.has_group(
                "user_websites.group_user_websites_service_account"
            )
        ):
            self = self._fold_context_defaults(vals_list)

        for vals in vals_list:
            if not vals.get("name") and vals.get("view_id"):
                view = self.env["ir.ui.view"].browse(vals["view_id"])
                if view.exists() and view.name:
                    vals["name"] = view.name

        # 1. Enforce Mixin Security
        # Ordering matters here: attribution logic must run after the step that
        # backfills the field it reads. This ownership check -- which back-fills a missing
        # `owner_user_id` to the acting user (see
        # `_check_proxy_ownership_create`'s own ADR-0082 auto-assign) --
        # runs BEFORE step 0's arch sanitization below. Step 0 calls
        # `_trigger_malicious_arch_violation(vals)` (no `records` argument)
        # the moment it strips malicious content, reading
        # `vals.get("owner_user_id")`/`vals.get("user_websites_group_id")`
        # directly. For the extremely common case of a caller that omits
        # both (relying on this exact auto-assign, e.g. stock website's own
        # "Add Page" controller), those were both still unset at that
        # point, so the automated violation report would be created with
        # `content_owner_id=False` AND `content_group_id=False`.
        # `ContentViolationReport.action_take_action_and_strike()` only
        # strikes `if report.content_owner_id: ... elif
        # report.content_group_id: ...` -- with both False, NEITHER branch
        # runs, so a user who injects SSTI/XSS into a brand-new page they
        # create (as opposed to editing an existing one, where `write()`
        # already passes `records=self` and this does not occur) is
        # never actually struck, even though the payload is correctly
        # stripped and `reported_by_user_id` correctly names them. Running
        # ownership enforcement (and its auto-assign backfill) before
        # sanitization avoids this with no loss of safety: nothing
        # is persisted by either step until 3.'s `super().create()` below,
        # and ownership validation happening first is if anything the more
        # correct order (validate the request is legitimate before
        # spending effort sanitizing its content).

        # See docs/bug_hunt_claims/.../acl_website_page.md. Unlike
        # write()/unlink() below, this method must enforce the real
        # ir.model.access perm_create against the actual caller, not only the
        # ownership-plausibility check above, since creation proceeds via
        # the service account (which always has create=1). Otherwise a
        # base.group_public caller could create a page owned by the shared public
        # user account by explicitly passing owner_user_id equal to their own
        # (public) user id, bypassing access_website_page_public's
        # perm_create=0. self.check_access("create") mirrors write()/
        # unlink()'s own existing calls and is a no-op for every legitimate
        # caller (internal/portal/admin all hold group_user_websites_user,
        # which grants create=1, via implied_ids).
        self.check_access("create")
        self._check_proxy_ownership_create(vals_list)
        for vals in vals_list:
            self._check_member_page_url(
                vals.get("url"), vals.get("owner_user_id"), vals.get("user_websites_group_id")
            )

        # 0. Sanitize arch to prevent Stored XSS
        if not (
            self.env.su
            or self.env.user.has_group("base.group_system")
            or self.env.user.has_group(
                "user_websites.group_user_websites_administrator"
            )
            or self.env.user.has_group(
                "user_websites.group_user_websites_service_account"
            )
        ):
            for vals in vals_list:
                for arch_field in ["arch", "arch_base", "arch_db"]:
                    if vals.get(arch_field):
                        sanitized_arch, modified = self._sanitize_user_arch(
                            vals[arch_field]
                        )
                        vals[arch_field] = sanitized_arch
                        if modified:
                            self._trigger_malicious_arch_violation(vals)

        if not (
            self.env.su
            or self.env.user.has_group("base.group_system")
            or self.env.user.has_group(
                "user_websites.group_user_websites_administrator"
            )
            or self.env.user.has_group(
                "user_websites.group_user_websites_service_account"
            )
        ):
            # `website_id` is deliberately not in this whitelist, so that an owner
            # cannot opt their own page out of multi-website tenant
            # isolation: otherwise a
            # non-admin caller could set/clear it directly via RPC
            # (`write({"website_id": False})`) -- Odoo core's own
            # `website.website_domain()` treats `website_id = False` as
            # "visible on every website in this instance," letting an
            # otherwise site-scoped page become resolvable under any other
            # website hosted by the same Odoo instance. There is
            # no legitimate case where a
            # user_websites page needs to be visible across multiple
            # websites/companies, and the only two legitimate setters of
            # `website_id` (`controllers/main.py`'s `create_site`/
            # `create_blog`) both call `create()`/`write()` via the
            # `user_websites_service_account` service account's own env,
            # which this check (see the group added above) now recognizes
            # as admin -- so excluding `website_id` here only affects a
            # non-admin, non-service-account caller, who had no legitimate
            # reason to set it in the first place.
            # `key` (the view key) is not member-settable: Odoo resolves a view by key and prefers a
            # website-specific one, so a member key such as website.layout could replace a stock view.
            allowed = {
                "name",
                "url",
                "arch",
                "arch_base",
                "arch_db",
                "is_published",
                "website_published",
                "type",
                "owner_user_id",
                "user_websites_group_id",
                "view_count",
                "mode",
                "active",
                "theme_template_id",
                "header_overlay",
                "header_color",
                "header_visible",
                "footer_visible",
                "website_meta_title",
                "website_meta_description",
                "website_meta_keywords",
                "website_meta_og_img",
                "seo_name",
            }
            for vals in vals_list:
                for k in list(vals.keys()):
                    if k not in allowed:
                        del vals[k]

        # [@ANCHOR: website_page_quota_check]

        # # Verified by [@ANCHOR: test_page_quota_limit]

        # # Verified by [@ANCHOR: test_page_limits]
        # 2. Quota Limit Check
        owner_ids = [
            vals.get("owner_user_id") for vals in vals_list if vals.get("owner_user_id")
        ]
        if owner_ids:
            unique_owner_ids = list(set(owner_ids))
            try:
                svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
                    "user_websites.user_websites_service_account"
                )
                users = (
                    self.env["res.users"].with_user(svc_uid).browse(unique_owner_ids)
                )
                user_limits = {user.id: user._get_page_limit() for user in users}
            except AccessError as e:
                _logger.debug(
                    "Service account not found during user quota check: %s", e
                )
                # Safe fallback using raw SQL if during DB initialization
                self.env.cr.execute(
                    "SELECT id FROM res_users WHERE login = 'sys_provisioner'"
                )
                row = self.env.cr.fetchone()
                # This fallback must assign its
                # result to `svc_uid`: `page_counts` a few lines below
                # (and every other reference in this block) reads `svc_uid`
                # -- the name the `try` branch's own (never-executed-in-
                # this-path) assignment uses. Assigning a different name would make every real call into this
                # `except` branch raise `UnboundLocalError`
                # immediately, so the fallback could never run
                # successfully; see the `create` claim for why the
                # triggering condition (`_get_service_uid` failing with
                # `AccessError`) doesn't match that helper's real failure
                # mode either, which is the more likely reason this was
                # never caught by a test.
                svc_uid = row[0] if row else 1
                users = (
                    self.env["res.users"].with_user(svc_uid).browse(unique_owner_ids)
                )
                user_limits = {user.id: user._get_page_limit() for user in users}

            self._lock_quota_rows(unique_owner_ids)
            existing_counts = {u_id: 0 for u_id in unique_owner_ids}
            page_counts = (
                self.env["website.page"]
                .with_user(svc_uid)
                ._read_group(
                    [("owner_user_id", "in", unique_owner_ids)],
                    ["owner_user_id"],
                    ["__count"],
                )
            )
            for owner, count in page_counts:
                existing_counts[owner.id] = count

            batch_counts = {u_id: 0 for u_id in unique_owner_ids}
            for vals in vals_list:
                o_id = vals.get("owner_user_id")
                if o_id:
                    batch_counts[o_id] += 1

            for o_id in unique_owner_ids:
                if existing_counts[o_id] + batch_counts[o_id] > user_limits[o_id]:
                    raise ValidationError(
                        _("You have reached your limit of %s website pages.")
                        % user_limits[o_id]
                    )

        group_ids = [
            vals.get("user_websites_group_id")
            for vals in vals_list
            if vals.get("user_websites_group_id")
        ]
        if group_ids:
            unique_group_ids = list(set(group_ids))
            try:
                svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
                    "user_websites.user_websites_service_account"
                )
            except AccessError as e:
                _logger.debug(
                    "Service account not found during group quota check: %s", e
                )
                self.env.cr.execute(
                    "SELECT id FROM res_users WHERE login = 'sys_provisioner'"
                )
                row = self.env.cr.fetchone()
                svc_uid = row[0] if row else 1
            global_limit = int(
                self.env["zero_sudo.security.utils"]._get_system_param(
                    "user_websites.global_website_page_limit", 100
                )
            )

            self._lock_quota_rows(unique_group_ids, group=True)
            existing_group_counts = {g_id: 0 for g_id in unique_group_ids}
            group_counts = (
                self.env["website.page"]
                .with_user(svc_uid)
                ._read_group(
                    [("user_websites_group_id", "in", unique_group_ids)],
                    ["user_websites_group_id"],
                    ["__count"],
                )
            )
            for group, count in group_counts:
                existing_group_counts[group.id] = count

            batch_group_counts = {g_id: 0 for g_id in unique_group_ids}
            for vals in vals_list:
                g_id = vals.get("user_websites_group_id")
                if g_id:
                    batch_group_counts[g_id] += 1

            for g_id in unique_group_ids:
                if (
                    existing_group_counts[g_id] + batch_group_counts[g_id]
                    > global_limit
                ):
                    raise ValidationError(
                        _("This group has reached its limit of %s website pages.")
                        % global_limit
                    )

        # 3. Apply Service Account to safely bypass standard ir.ui.view creation restrictions
        try:
            svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
                "user_websites.user_websites_service_account"
            )
            # ADR-0001: All service account mutations must include appropriate context
            self_svc = self.with_user(svc_uid).with_context(mail_notrack=True)

            records = super(WebsitePage, self_svc).create(vals_list)
        except AccessError as e:
            _logger.debug(
                "Service account not found during page create bypass: %s", e
            )
            records = super(WebsitePage, self).create(vals_list)
        records._invalidate_cloudflare_cache()
        return records

    # [@ANCHOR: user_websites:fn_check_member_page_url]
    def _check_member_page_url(self, url, owner_user_id, group_id):
        """A member (not an administrator or service account) may only put a page at /<own slug> or
        under /<own slug>/. The site editor already builds such addresses; this stops a direct ORM or
        RPC create/write from claiming /privacy, /shop-news or another member's /<slug>."""
        # Verified by [@ANCHOR: test_member_page_url_stays_in_own_namespace]
        env = self.env
        if (
            env.su
            or env.user.has_group("base.group_system")
            or env.user.has_group("user_websites.group_user_websites_administrator")
            or env.user.has_group("user_websites.group_user_websites_service_account")
            or env.user.has_group("user_websites.group_user_websites_ownership_bypass")
            or not url
        ):
            return
        svc = env["zero_sudo.security.utils"]._get_service_env("user_websites.user_websites_service_account")
        owner = svc["res.users"].browse(owner_user_id) if owner_user_id else svc["user.websites.group"].browse(group_id or 0)
        slug = owner.website_slug if owner else False
        if not slug or not (url == f"/{slug}" or url.startswith(f"/{slug}/")) or ".." in url.split("/"):
            raise AccessError(_("A page address must be your own site address or below it."))

    # [@ANCHOR: website_page_check_access]
    def check_access(self, operation):
        # # Verified by [@ANCHOR: test_acl_overhead_loop_elimination]
        """
        Proactively catch write/unlink access violations for standard users on pages they don't own.
        This prevents Odoo's core `ir.rule` engine from generating massive amounts of INFO log spam
        (cybercrud) every time an internal user visits a public page and the frontend evaluates
        if they should see the 'Edit' button.
        """
        if operation in ("write", "unlink") and not self.env.su and self:
            if self.env.user.has_group(
                "user_websites.group_user_websites_user"
            ) and not self.env.user.has_group(
                "user_websites.group_user_websites_administrator"
            ):
                user_id = self.env.user.id

                # ADR-0022: Pre-fetch group memberships to prevent N+1 lazy-load queries in the loop
                group_ids = self.mapped("user_websites_group_id").ids
                member_map = {}
                if group_ids:
                    svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
                        "user_websites.user_websites_service_account"
                    )
                    groups = (
                        self.env["user.websites.group"]
                        .with_user(svc_uid)
                        .browse(group_ids)
                    )
                    for g in groups:
                        member_map[g.id] = set(g.member_ids.ids)

                for page in self:
                    is_owner = page.owner_user_id.id == user_id
                    is_group_member = (
                        page.user_websites_group_id
                        and user_id
                        in member_map.get(page.user_websites_group_id.id, set())
                    )
                    if not is_owner and not is_group_member:
                        raise AccessError(
                            _(
                                "Access Denied: You do not have permission to modify this page."
                            )
                        )
        return super(WebsitePage, self).check_access(operation)

    # [@ANCHOR: website_page_write]
    def write(self, vals):
        # # Verified by [@ANCHOR: test_tenant_view_isolation]
        self.check_access("write")
        self._check_proxy_ownership_write(vals)
        if "url" in vals:
            for page in self:
                self._check_member_page_url(
                    vals["url"], page.owner_user_id.id, page.user_websites_group_id.id
                )

        if not (
            self.env.su
            or self.env.user.has_group("base.group_system")
            or self.env.user.has_group(
                "user_websites.group_user_websites_administrator"
            )
            or self.env.user.has_group(
                "user_websites.group_user_websites_service_account"
            )
        ):
            # See create()'s own identical handling for the full explanation:
            # `website_id` is excluded from this whitelist (an owner must not be
            # able to opt their own page out of multi-website
            # tenant isolation), and the service-account group is included above
            # so the two legitimate callers that DO set it stay unaffected.
            # `key` (the view key) is not member-settable: Odoo resolves a view by key and prefers a
            # website-specific one, so a member key such as website.layout could replace a stock view.
            allowed = {
                "name",
                "url",
                "arch",
                "arch_base",
                "arch_db",
                "is_published",
                "website_published",
                "type",
                "owner_user_id",
                "user_websites_group_id",
                "view_count",
                "mode",
                "active",
                "theme_template_id",
                "header_overlay",
                "header_color",
                "header_visible",
                "footer_visible",
                "website_meta_title",
                "website_meta_description",
                "website_meta_keywords",
                "website_meta_og_img",
                "seo_name",
            }
            for k in list(vals.keys()):
                if k not in allowed:
                    del vals[k]

        if not (
            self.env.su
            or self.env.user.has_group("base.group_system")
            or self.env.user.has_group(
                "user_websites.group_user_websites_administrator"
            )
            or self.env.user.has_group(
                "user_websites.group_user_websites_service_account"
            )
        ):
            for arch_field in ["arch", "arch_base", "arch_db"]:
                if arch_field in vals:
                    sanitized_arch, modified = self._sanitize_user_arch(
                        vals[arch_field]
                    )
                    vals[arch_field] = sanitized_arch
                    if modified:
                        if (
                            len(
                                {
                                    (
                                        r.owner_user_id.id,
                                        r.user_websites_group_id.id,
                                    )
                                    for r in self
                                }
                            )
                            > 1
                        ):
                            raise ValidationError(
                                _(
                                    "A page-content edit cannot span pages "
                                    "belonging to different owners or groups. "
                                    "Edit each owner's pages separately."
                                )
                            )
                        self._trigger_malicious_arch_violation(vals, records=self)

        # Identify URLs to invalidate before mutating
        pages_to_invalidate = [p.url for p in self if p.url]

        # [@ANCHOR: user_websites:website_page_write_reentrancy_guard]
        # Verified by [@ANCHOR: COMM_test_page_publish_toggle_signals_once]
        # website_published is a compute/inverse field (stock Odoo's
        # WebsitePublishedMultiMixin): writing it makes _inverse_website_published()
        # do `record.is_published = record.website_published`, and assigning a plain
        # stored field on a recordset goes through the ORM's own public write() --
        # i.e. THIS method, again, recursively, for the SAME logical toggle. Without
        # this guard, both the outer call (vals={'website_published': ...}) and the
        # inner recursive one (vals={'is_published': ...}) matched the invalidation
        # condition below and fired it twice. The flag is only ever set True on the
        # super().write() call immediately below, so it's absent (falsy) on this
        # method's own first, outer entry and present only on the recursive re-entry
        # triggered from inside that same super().write() call.
        already_invalidating = self.env.context.get(
            "_website_page_cache_invalidation_in_progress"
        )

        try:
            svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
                "user_websites.user_websites_service_account"
            )
            # ADR-0001: All service account mutations must include appropriate context
            self_svc = self.with_user(svc_uid).with_context(
                mail_notrack=True,
                _website_page_cache_invalidation_in_progress=True,
            )

            res = super(WebsitePage, self_svc).write(vals)
        except AccessError as e:
            _logger.debug(
                "Service account not found during page write bypass: %s", e
            )
            res = super(
                WebsitePage,
                self.with_context(_website_page_cache_invalidation_in_progress=True),
            ).write(vals)

        if not already_invalidating:
            # Targeted DB NOTIFY invalidation (O(1) line eviction instead of global clear)
            if "url" in vals or "website_published" in vals or "is_published" in vals:
                utils = self.env["zero_sudo.security.utils"]
                urls_to_notify = list(pages_to_invalidate)
                if "url" in vals and vals["url"] not in urls_to_notify:
                    urls_to_notify.append(vals["url"])
                if urls_to_notify:
                    # _notify_cache_invalidation() itself delegates to
                    # distributed_redis_cache's notify_model_invalidation() (local
                    # + Redis eviction at postcommit, plus the cross-worker
                    # pg_notify), so nothing further is needed here.
                    utils._notify_cache_invalidation("website.page", urls_to_notify)

            self._invalidate_cloudflare_cache()

        return res

    # [@ANCHOR: user_websites:COMM_website_page_unlink]
    def unlink(self):
        self.check_access("unlink")

        pages_to_invalidate = [p.url for p in self if p.url]
        self._invalidate_cloudflare_cache()

        try:
            svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
                "user_websites.user_websites_service_account"
            )
            # ADR-0001: All service account mutations must include appropriate context
            self_svc = self.with_user(svc_uid).with_context(mail_notrack=True)
            res = super(WebsitePage, self_svc).unlink()
        except AccessError as e:
            _logger.debug(
                "Service account not found during page unlink bypass: %s", e
            )
            res = super(WebsitePage, self).unlink()
        except psycopg2.OperationalError as e:
            if e.pgcode in ('40001', '40P01'):
                _logger.debug(
                    "SerializationFailure during page unlink bypass, allowing retry: %s",
                    e,
                )
                raise
            _logger.error("Failed page unlink bypass execution: %s", e)
            raise

        utils = self.env["zero_sudo.security.utils"]
        if pages_to_invalidate:
            # See write(): this one call is the whole invalidation.
            utils._notify_cache_invalidation("website.page", pages_to_invalidate)

        return res

    # Lua, so the decrement and the removal of a drained key are one atomic step on the Redis server: an INCR from a
    # page view can land between a DECRBY and a separate DEL, and that view would be lost. A key that reaches zero (or
    # below) is deleted; before 2026-10-19 it stayed at "0" for ever, was read again by every run, and kept the cron
    # re-triggering itself (see _flush_redis_view_counters).
    _FLUSH_DECREMENT_LUA = (
        "local v = redis.call('DECRBY', KEYS[1], ARGV[1]) "
        "if v <= 0 then redis.call('DEL', KEYS[1]) end "
        "return v"
    )
    _FLUSH_BATCH_KEYS = 1000

    @api.model
    # [@ANCHOR: website_page_flush_redis_view_counters]
    def _flush_redis_view_counters(self):
        """
        Cron job to flush Redis view counters to the PostgreSQL database.
        Uses _trigger() for batching if there are more keys than one run takes (ADR-0022).

        Root cause of the 2026-10 storm (cron 41 ran ~500k times a day instead of every 15 minutes): (1) a flushed
        key was only DECRBY'd, so it stayed in Redis at "0", was read again by every run and counted as work;
        (2) the scan restarted at cursor 0 every run and stopped after one call, and Redis's SCAN returns a non-zero
        cursor whenever the keyspace is larger than COUNT (hams1 holds ~2000 cache keys), so every run that found any
        key ended with _trigger() -- which runs the cron again at once. Now: the scan is walked to the end (or until a
        batch is full), drained keys are deleted, zero values are skipped, and the cron re-triggers itself only when
        the batch was full AND this run drained at least one key, so each re-trigger makes progress and the chain
        ends. Nothing found means nothing triggered; the 15-minute schedule does the rest.
        """
        db_name = self.env.cr.dbname
        keys = []
        cursor = 0
        try:
            while True:
                cursor, found = redis_client.scan(
                    cursor=cursor, match=f"views:{db_name}:page:*", count=1000
                )
                keys.extend(found)
                if cursor == 0 or len(keys) >= self._FLUSH_BATCH_KEYS:
                    break
        except redis.exceptions.RedisError as e:
            _logger.error(f"Failed to connect to Redis for view counter flush: {e}")
            return
        batch_full = cursor != 0 or len(keys) > self._FLUSH_BATCH_KEYS  # keys remain for another run
        keys = list(dict.fromkeys(keys))[: self._FLUSH_BATCH_KEYS]  # SCAN may return a key twice

        if not keys:
            return

        try:
            pipe = redis_client.pipeline()
            for key in keys:
                pipe.get(key)
            results = pipe.execute()
        except redis.exceptions.RedisError as e:
            _logger.error(f"Failed to read Redis view counters: {e}")
            return

        updates = []
        drained = []  # (key, amount to remove from Redis)
        for key, val in zip(keys, results):
            if val is None:
                continue
            try:
                page_id = int(key.split(":")[-1])
                increment = int(val)
            except ValueError:
                _logger.warning(
                    "Failed to parse Redis key or value for view count."
                )
                continue
            # A counter at zero has nothing to flush, but its key is removed so it is not found again.
            drained.append((key, increment))
            if increment > 0:
                updates.append((increment, page_id))

        if drained:
            try:
                if updates:
                    # Optimized multi-record update using Postgres Procedure
                    # Reduces round-trips to exactly one.
                    # Tests [@ANCHOR: procedure_flush_view_counters]
                    self.env.cr.execute(
                        "SELECT user_websites_flush_view_counters(%s)",
                        (json.dumps([{"inc": inc, "pid": pid} for inc, pid in updates]),),
                    )

                is_test = self.env["zero_sudo.security.utils"]._is_test_mode()
                if not is_test:
                    self.env.cr.commit()
            # A failed SQL write (a `psycopg2.Error`, e.g. the stored procedure failing, or the commit) is logged and
            # rolled back with the Redis counters untouched, so the next run flushes the same views again.
            except psycopg2.Error:  # audit-ignore-catch-all
                is_test = self.env["zero_sudo.security.utils"]._is_test_mode()
                if not is_test:
                    self.env.cr.rollback()
                _logger.exception("Error updating PostgreSQL view counts")
                return

            # Drain Redis only after the SQL write is in: a failed write loses nothing. Each key loses exactly the
            # amount just written, so views that arrived meanwhile stay counted. If Redis fails here the same views are
            # counted again next run (rare); the old drain-first order lost them whenever the write failed.
            try:
                del_pipe = redis_client.pipeline()
                for key, increment in drained:
                    del_pipe.eval(self._FLUSH_DECREMENT_LUA, 1, key, increment)
                del_pipe.execute()
            except redis.exceptions.RedisError:
                _logger.exception("Failed to drain Redis view counters after the SQL write")
                return

            if batch_full:
                svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
                    "user_websites.user_websites_service_account"
                )
                cron = self.env.ref(
                    "user_websites.ir_cron_flush_view_counters", raise_if_not_found=False
                )
                if cron:
                    cron.with_user(svc_uid).with_context(mail_notrack=True)._trigger()
