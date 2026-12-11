# SPDX-License-Identifier: AGPL-3.0-or-later
"""Pure helpers for tenant_sites: host normalization and the public-path allow-list.

Nothing here touches Odoo, so the same code is unit-tested without a database.
"""

import re

# \Z, not $: in Python `$` also matches before a final newline, so "a\n" would be a label.
LABEL_RE = re.compile(r"(?!-)[a-z0-9-]{1,63}(?<!-)\Z")
SAFE_METHODS = ("GET", "HEAD", "OPTIONS")

# Paths a public tenant website may answer through a route. Every other path is not a route on a
# tenant host: it falls through to the website's own page and redirect lookup, then to a 404.
TENANT_PATH_ALLOW = re.compile(
    r"^(?:/\Z"
    r"|/blog(?:/|\Z)"
    r"|/web/(?:assets|static)/"
    r"|/web/(?:image|content)(?:/|\Z)"
    r"|/website/(?:static|image)(?:/|\Z)"
    r"|/website/translations\Z"
    r"|/[a-z0-9_]+/static/"
    r"|/robots\.txt\Z"
    r"|/feed\Z"
    # GET routes the website's frontend reaches: lazy-loaded asset bundles (assets.js loadBundle), the language
    # switcher, footer social-media links, the site search and the Search Console verification file.
    r"|/web/bundle/[A-Za-z0-9_.@-]+\Z"
    r"|/website/lang/[A-Za-z0-9_.@-]+\Z"
    r"|/website/social/[A-Za-z0-9_.@-]+\Z"
    r"|/website/search(?:/|\Z)"
    r"|/google[A-Za-z0-9]{16}\.html\Z"
    r"|/sitemap[^/]*\.xml\Z"
    r"|/favicon\.ico\Z"
    # The background shapes (SVG) a website's sections use: /html_editor/shape/html_builder/Origins/01.svg (web_editor/ is the old name).
    r"|/(?:html|web)_editor/shape/[A-Za-z0-9_]+/[A-Za-z0-9_./-]+\Z)"
)
# Controllers whose routes may answer on a tenant host (Python module prefixes of the endpoint).
TENANT_MODULE_ALLOW = (
    "odoo.addons.website.",
    "odoo.addons.website_blog.",
    # user_websites' overrides of the stock blog routes (same paths, 301 for member blogs only);
    # without this a tenant's /blog answered 404 once the override replaced the stock endpoint
    # (perens.com, 2026-10-29). The module's other routes live under /<slug>/..., which
    # TENANT_PATH_ALLOW refuses on a tenant host.
    "odoo.addons.user_websites.controllers.blog_urls",
    # ham_init's /feed: where feed readers subscribed to a tenant's old WordPress address land; it redirects to the tenant's
    # blog feed (postopen.org /feed answered 404 on every poll, about 300 a day, because neither the path nor this module was allowed).
    "odoo.addons.ham_init.controllers.site_feed",
    "odoo.addons.web.",
    "odoo.addons.html_editor.",  # only the shape route passes TENANT_PATH_ALLOW; its other routes are refused by path
    "odoo.addons.http_routing.",
    "odoo.addons.edge_cache.",
)
# These two paths exist in both web and website; only the website controller may answer them, and the two ham_init
# controllers that extend the website's `/` (they answer only their own hosts and call super() for every other, a tenant
# host included). Without them a tenant's home page was refused whenever ham_init was installed, because the routing
# map's endpoint for `/` is then ham_init's override, not the website's.
WEBSITE_ROOT_EXTENSIONS = (
    "odoo.addons.ham_init.controllers.ham_net_site",
    "odoo.addons.ham_init.controllers.crawler_host",
)
WEBSITE_ONLY_PATHS = ("/", "/robots.txt")


# [@ANCHOR: tenant_sites:COMM_normalize_host]
# Verified by [@ANCHOR: tenant_sites:COMM_test_normalize_host]
def normalize_host(raw):
    """Lowercase ASCII (punycode) hostname without port or trailing dot, or "" if it is not a
    plausible DNS name. IP literals and anything with odd characters are refused."""
    if not raw or not isinstance(raw, str):
        return ""
    text = raw.strip().lower()
    if text.startswith("["):
        return ""
    if ":" in text:
        text, _sep, port = text.partition(":")
        if not port.isdigit():
            return ""
    text = text.rstrip(".")
    if not text or len(text) > 253:
        return ""
    try:
        text = text.encode("idna").decode("ascii")
    except UnicodeError:
        return ""
    labels = text.split(".")
    if len(labels) < 2 or all(label.isdigit() for label in labels):
        return ""
    if not all(LABEL_RE.match(label) for label in labels):
        return ""
    return text


# [@ANCHOR: tenant_sites:COMM_original_host]
# Verified by [@ANCHOR: tenant_sites:COMM_test_original_host]
def original_host(environ):
    """The Host header as the client sent it.

    Odoo's proxy_mode runs werkzeug's ProxyFix with x_host=1, which REPLACES HTTP_HOST by the
    client-supplied X-Forwarded-Host header. ProxyFix keeps the original in
    environ["werkzeug.proxy_fix.orig"]; this reads that, never the rewritten value."""
    orig = environ.get("werkzeug.proxy_fix.orig") or {}
    return orig.get("HTTP_HOST") or environ.get("HTTP_HOST") or ""


# [@ANCHOR: tenant_sites:COMM_host_matches]
# Verified by [@ANCHOR: tenant_sites:COMM_test_host_matches]
def host_matches(host, patterns):
    """True when `host` equals a pattern or fits a leading wildcard (`*.example.com` matches
    `a.example.com` and `a.b.example.com`, not `example.com`)."""
    for pattern in patterns:
        if pattern.startswith("*."):
            if host.endswith(pattern[1:]) and len(host) > len(pattern) - 1:
                return True
        elif host == pattern:
            return True
    return False


# [@ANCHOR: tenant_sites:COMM_valid_host_pattern]
# Verified by [@ANCHOR: tenant_sites:COMM_test_valid_host_pattern]
def normalize_host_pattern(raw):
    """A host, or `*.` followed by a host, normalized; "" when it is neither."""
    text = (raw or "").strip().lower()
    if text.startswith("*."):
        base = normalize_host(text[2:])
        return "*." + base if base else ""
    return normalize_host(text)


# [@ANCHOR: tenant_sites:COMM_strip_lang_prefix]
# Verified by [@ANCHOR: tenant_sites:COMM_test_strip_lang_prefix]
def strip_lang_prefix(path, url_codes):
    """`path` without a leading installed-language segment ("/fr/blog" -> "/blog", "/fr" -> "/"), as Odoo's
    routing reads it; any other path is returned unchanged."""
    head, _sep, rest = (path or "").partition("/")[2].partition("/")
    if head and head in url_codes:
        return "/" + rest
    return path


# [@ANCHOR: tenant_sites:COMM_tenant_path_allowed]
# Verified by [@ANCHOR: tenant_sites:COMM_test_tenant_path_allowed]
def tenant_path_allowed(path):
    return bool(TENANT_PATH_ALLOW.match(path or ""))


# [@ANCHOR: tenant_sites:COMM_tenant_module_allowed]
# Verified by [@ANCHOR: tenant_sites:COMM_test_tenant_module_allowed]
def tenant_module_allowed(path, module_name):
    """Whether the controller module that matched `path` may answer on a tenant host."""
    name = module_name or ""
    if path in WEBSITE_ONLY_PATHS:
        return name.startswith(("odoo.addons.website.",) + (WEBSITE_ROOT_EXTENSIONS if path == "/" else ()))
    return name.startswith(TENANT_MODULE_ALLOW)
