# tenant_sites

Serve other sites (perens.com, postopen.org, ...) as websites of this one Odoo, isolated from the
main site. The architecture decision is hams.com ADR 0106.

## How a request is classified (`models/ir_http.py`)

Classification depends on the hostname the client sent (`werkzeug.proxy_fix.orig`, never an
`X-Forwarded-Host`), and the request is refused (400) when it differs from the one Odoo would use. A
request whose Host is not a domain name (`localhost`, an IP address, a one-word name such as the
`odoo` host this machine's own daemons may use) is never classified and is served as before, which
keeps the JSON-2 callers, the test harness and operators on loopback working. Nothing depends on
`CF-Ray` being present for a real domain name, so an operator can check a tenant over loopback with a
`Host:` header.

| Kind | Hostname | Served |
|---|---|---|
| main | matches `tenant.site.own.host` (or an `edge.routing.domain`) | exactly as before |
| tenant | in `tenant.site.host` | that website only, GET/HEAD only, public paths only |
| parking | a `parking.domain` (module `parking`) | the parked page |
| unknown | anything else (once main hostnames are configured) | uncached 404 |

A tenant hostname selects the tenant's website (`models/website.py`) and, while the request is
served, `website.page`, `website.menu`, `website.rewrite`, `blog.blog` and `blog.post` only find
that website's own records (`models/scoped_content.py`), so records shared by every website (empty
`website_id`) never show on a tenant. Routes: only the paths of `utils.TENANT_PATH_ALLOW`, only
from `website`, `website_blog`, `web`, `http_routing`, `edge_cache` controllers (`utils.tenant_module_allowed`);
every other path falls through to the tenant website's own page/redirect lookup, then 404. The
backend, login, `/jsonrpc`, `/xmlrpc`, `/json/2`, `/websocket`, `/website/info` are therefore 404 on a tenant host, and so is
any route of a `hams_com` module.

## Tunnel guard (`models/cloudflare_tunnel.py`)

`cloudflare.tunnel._ingress_problems` is extended: a push is refused while any tenant hostname exists
and a rule has a path but no hostname (it would send tenant and parked hostnames to a daemon port).
`cloudflare.tunnel._build_ingress()` returns the list a push would send, with no network call.

It also refuses a push that drops a tenant's explicit `/static/` rule (`_static_rule_problems`, `[@ANCHOR: tenant_sites:COMM_static_rule_problems]`). A tenant site whose files are served
by a separate static file server records it in `tenant.site.static_service` (for example
`http://localhost:18201` for perens.com); every hostname of such a site must then have a rule with that
hostname, the path `^/static/` and that service, or the push is refused with the missing hostnames named
(the catch-all would otherwise send them to Odoo, which answers 404). The 1.1 migration adopts the sites that
already have those rules, so the guard protects them from the first push.

## REQUEST_URI (`models/ir_http.py`)

### `[@ANCHOR: tenant_sites:ensure_request_uri]` `ir.http._tenant_ensure_request_uri()`

**Purpose.** Odoo's `website` module reads `request.httprequest.environ['REQUEST_URI']` without a default in `_serve_redirect` and in the canonical
URL of every page it renders. Werkzeug's server (Odoo's HTTP workers) sets that key; the gevent server of the websocket worker (port 8072) does not.
nginx sends everything under the prefix `/websocket` to that worker, so `/websocket.js` and `/websocket.js.map` (browsers and extensions ask for them) reached
Odoo without the key and ended in `KeyError` and HTTP 500 (tickets 134 and 136, 2026-11-03). Called first thing by `_match`, which every request passes through, so pages that match a route
(`/web/login`) are covered as well as the fallback.

**Call interface.**

| Name | Type | Meaning |
|---|---|---|
| (none) | | A classmethod; works on the current `odoo.http.request`. |
| returns | `None` | Nothing. |

Effect: when `REQUEST_URI` is missing it is set to the request's `RAW_URI` if the server provided one, otherwise to `PATH_INFO` plus `?` and `QUERY_STRING`
when there is a query string. A value that is already present is never changed. Errors: none; it needs an active `request`.

**Special concerns.** Synchronous, no database, no locks, idempotent. It only adds a key to the request's own WSGI (Python web-application interface) environment, so it cannot change which
page is served; it is not a security check and the value is used only to look up redirects and to build canonical URLs.

**See also.** Test `test_a_request_without_request_uri_is_a_404_not_a_server_error` in `tests/test_http.py` (a real request with the key removed from the server's environment);
`[@ANCHOR: tenant_sites:COMM_match_guard]`, the caller.

## Model and request helpers

- `[@ANCHOR: tenant_sites:COMM_strip_lang_prefix]` `utils.strip_lang_prefix(path, url_codes)` removes a leading installed-language segment (`/fr/blog` -> `/blog`, `/fr` -> `/`) and returns any other path unchanged. Odoo strips that prefix only after the tenant check, so `_tenant_match` judges the path without it. **Tests:** `test_strip_lang_prefix`, `TestTenantSitesHttp.test_tenant_language_prefix_is_judged_like_the_plain_path`.
- `[@ANCHOR: tenant_sites:tenant_sitemap_own_urls]` `website._enumerate_pages()` (the list behind `/sitemap.xml`) on a tenant website yields only that website's own pages and the addresses a tenant host may route (`utils.tenant_path_allowed`: the home page, `/blog`); Odoo's own list also names every page with no website and the plain route of every other module's controller, which on a tenant host answer 404. Other websites are untouched. **Tests:** `TestTenantSitesHttp.test_tenant_sitemap_lists_only_own_urls`.
- `[@ANCHOR: tenant_sites:COMM_scoped_tags]` `blog.tag` has no website of its own, and Odoo answers `/blog/tag/<anything>-<id>` with a redirect to the tag's real name, so on a tenant host any tag id gave away the name of a tag only another website uses. While a tenant request is served, `blog.tag` searches and `exists()` see only the tags of that website's posts (`_tenant_tag_ids`). **Tests:** `TestTenantSitesHttp.test_a_blog_tag_of_another_website_is_not_known_on_a_tenant_host`.
- `[@ANCHOR: tenant_sites:COMM_scoped_tag_exists]` `blog.tag.exists()` and `[@ANCHOR: tenant_sites:COMM_scoped_tag_search]` `blog.tag._search()` apply `_tenant_tag_ids` on a tenant request; the model is `[@ANCHOR: tenant_sites_scoped_content_blog_tag]` `blog.tag` (no fields added). **Tests:** the same test.
- `[@ANCHOR: tenant_sites:COMM_search_own_content]` `website._search_get_details()` on a tenant website keeps only the `website.page` and `blog.post` details and limits both to that website. Odoo's "all" search also asks every other installed module (events, forum, products) and takes records with no website, which would list main-site content on the tenant host's `/website/search`. **Tests:** `TestTenantSitesHttp.test_tenant_site_search_lists_only_its_own_pages_and_posts`.
- `[@ANCHOR: tenant_sites:tenant_sitemap_routing_map]` `ir.http.routing_map()` with the context key `tenant_sitemap` returns only the rules a tenant host may answer (`utils.tenant_path_allowed` and `tenant_module_allowed`); a tenant website's sitemap builder runs with that key, so Odoo does not run every module's URL generator (about 9,900 main-site URLs, a 3 s rebuild) just to drop the results. Without the key it is Odoo's own map. `[@ANCHOR: tenant_sites:tenant_sitemap_rules]` is the filter itself. **Tests:** `TestTenantSitesHttp.test_tenant_sitemap_builder_sees_only_tenant_routes`.
- `[@ANCHOR: tenant_sites:rule_module]` `_rule_module(rule)` is the Python module of the code a routing rule runs: the route's `original_endpoint` module, or the endpoint function's own module when it is not an Odoo route wrapper (such a rule raised AttributeError and made every tenant `/sitemap.xml` a 500). **Tests:** `TestTenantSitesHttp.test_rule_module_of_a_plain_function`.
- `[@ANCHOR: tenant_sites:compute_kind]` `ir.http._tenant_compute_kind()` (a classmethod, called once per request through `_tenant_kind`) returns the kind of the current request: `main` when there is no usable Host or it matches a main-site pattern or an `edge.routing.domain`, `reject` when the Host differs from the one Odoo would use (a forged `X-Forwarded-Host`), `tenant` when the host belongs to an active tenant site (it also records that website in the request memo), a module's own kind from `_tenant_extra_kind` (parking), `unknown` otherwise; with no main patterns configured every non-tenant host is `main`. Reads the database through the service account, writes nothing but the memo. **Tests:** `TestTenantSitesHttp.test_forged_forwarded_host_is_rejected` and `test_unknown_hosts_get_an_uncached_404_with_no_cookie`, which drive the reject and unknown kinds through real requests.
- `[@ANCHOR: tenant_sites:site_service_env]` `tenant.site._service_env()` and `[@ANCHOR: tenant_sites:host_service_env]` `tenant.site.host._service_env()` return an environment running as `tenant_sites.user_tenant_sites_service`, the account the request router uses to read the tenant tables (the public user has no access to them). The site version delegates to the host one; neither takes arguments. **Tests:** `TestTenantSitesModels.test_both_service_env_helpers_run_as_the_tenant_sites_service_account`.
- `[@ANCHOR: tenant_sites:hide_foreign_layout_views]` `tenant.site._hide_foreign_layout_views()` (on a recordset of sites) deactivates, for each site's own website only, every generic active view of another author's module that extends a layout, by writing `active=False` with that `website_id` in the context so Odoo makes a per-website copy; the main site and other tenants keep theirs. Repeating it changes nothing. Called by `_apply_public_layout`. **Tests:** `TestTenantSitesHttp.test_a_tenant_site_gets_the_plain_layout_without_other_authors_additions`.
- `[@ANCHOR: tenant_sites:edge_domain_not_a_site_host]` `edge.routing.domain._check_not_a_site_host()` is a constraint on the domain `name` (added to the model by this module). A member's custom domain must not be a hostname that a tenant website (`tenant.site.host`) or the main site (`tenant.site.own.host`) already answers for: names are compared stripped and in lower case, the lookup runs as the `tenant_sites` service account, and a clash raises a ValidationError saying the name is already a hostname of a tenant website or of the main site. Test: `tests/test_models.py::test_a_custom_domain_cannot_be_a_tenant_or_main_site_hostname`.
- `[@ANCHOR: tenant_sites:site_write]` `tenant.site.write(vals)` and `[@ANCHOR: tenant_sites:site_unlink]` `tenant.site.unlink()` perform the normal write or delete, then clear the `assets` cache and the registry cache, because a tenant's asset bundles and routing depend on the site records; both return what core returns. `write` takes the values to store and returns True; `unlink` takes no arguments and returns True. Neither catches or adds an error: an access or constraint error from core passes through, and the caches are then not cleared because the operation did not complete. The cache clearing is the special concern: without it a renamed or removed tenant keeps being served from a stale bundle or routing entry until the server restarts. **Tests:** `TestTenantSitesModels.test_changing_or_removing_a_site_clears_the_asset_and_registry_caches`. A write that changes `website_id` also runs `_apply_public_layout()` for the new website (hides its sign-in link and foreign layout views, as `create` does). **Tests:** `TestTenantSitesModels.test_moving_a_site_to_another_website_hides_its_sign_in_link`.
- `[@ANCHOR: tenant_sites:kept_module_create]`, `[@ANCHOR: tenant_sites:kept_module_write]`, `[@ANCHOR: tenant_sites:kept_module_unlink]` `tenant.site.kept.module` `create(vals_list)`, `write(vals)` and `unlink()` do the normal operation, then clear the `assets` and registry caches, because the list of kept modules decides what every tenant's bundles contain. `create` takes a list of value dictionaries and returns the new records; `write` takes the values and returns True; `unlink` takes no arguments and returns True. They add no check of their own and raise nothing beyond what core raises. The special concern is that one change to this list affects every tenant at once, so both caches are cleared for the whole registry and not per site. **Tests:** `TestTenantSitesModels.test_the_kept_module_list_clears_the_asset_and_registry_caches_on_every_change`.
- `[@ANCHOR: tenant_sites:own_host_create]` `tenant.site.own.host.create(vals_list)` and `[@ANCHOR: tenant_sites:own_host_write]` `write(vals)` normalize `name` with `utils.normalize_host_pattern` in the caller's values before storing (lower case, one leading `*.` wildcard allowed) and raise `ValidationError` for a value that is not a valid hostname or pattern (`*`, `*.`, `x y`); a write without `name` is passed on unchanged. `create` takes a list of value dictionaries and returns the new records, `write` takes one dictionary and returns True. The dictionaries are changed in place, so the stored name is always the normalized one. The `ValidationError` is raised before anything is stored. **Tests:** `TestTenantSitesModels.test_own_host_patterns` (create) and `test_an_own_host_pattern_is_normalized_on_write_and_a_bad_one_is_refused`.
- `[@ANCHOR: tenant_sites:own_host_not_tenant]` `tenant.site.own.host` refuses (`ValidationError`) a name or wildcard that matches an existing tenant hostname, the mirror of the check on `tenant.site.host`: main-site patterns are matched first, so such a pattern would serve the tenant's hostname as the main site. **Tests:** `TestTenantSitesModels.test_a_main_site_pattern_cannot_cover_a_tenant_hostname`.

## Not done here

DNS records and Cloudflare Custom Hostnames. The `cloudflare` module has a `cloudflare.dns.record` model but it is data only (no push), and
`edge.routing.domain` provisions a real Custom Hostname on create, so do not create one for a zone that
is already in the account.

### `TenantSitesRoutingDomain` [@ANCHOR: tenant_sites:struct_routing_domain]

An extension of `edge.routing.domain` (`models/edge_routing_domain.py`). It adds no field. It adds one constraint on the existing `name` field, a member's custom domain: the name, compared without case or surrounding space, may not already be a hostname of a tenant website or of the main site.
