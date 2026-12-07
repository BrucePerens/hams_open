# -*- coding: utf-8 -*-
# Copyright © HAMS project. AGPL-3.0-or-later.
{
    "name": "Cloudflare Edge Orchestration",
    "summary": "Generalized CDN Edge Orchestration, Proactive Purging, and WAF Management.",
    "description": "Generalized CDN Edge Orchestration, Proactive Purging, and WAF Management.",
    "author": "Open Source Community",
    "category": "Website",
    "version": "1.14",
    "license": "AGPL-3",
    "depends": [
        "base",
        "zero_sudo",
        "website",
        "website_blog",
        "website_sale",
        "edge_routing",
        "knowledge",
        "caching",
        # The Cloudflare-CDN-Cache-Control headers, the cookie rules for edge-cacheable pages and the
        # CSRF refresh live there, so a tenant instance can use them without this module.
        "edge_cache",
        # Already an indirect dependency via edge_routing/caching; made direct because
        # trusted_ip_ranges.py imports it explicitly (get_redis_connection()).
        "distributed_redis_cache",
    ],
    "data": [
        "security/security_data.xml",
        "security/ir.model.access.csv",
        "security/config_parameter_rules.xml",
        "data/cron.xml",
        "data/republish_trusted_ip_ranges.xml",
        "data/cache_rules.xml",
        "views/tunnel_wizard_views.xml",
        "views/res_config_settings_views.xml",
        "views/cloudflare_menus.xml",
        "views/ip_ban_views.xml",
        "views/waf_rule_views.xml",
        "views/config_backup_views.xml",
        "views/purge_wizard_views.xml",
        "views/zone_settings_wizard_views.xml",
        "views/tunnel_views.xml",
        "views/hostname_pending_delete_views.xml",
        "views/cloudflare_features_views.xml",
    ],
    "knowledge_docs": [
        {
            "name": "Cloudflare Edge Orchestration Documentation",
            "path": "data/documentation.html",
            "icon": "☁️",
            "category": "workspace",
        }
    ],
    "assets": {
        "web.assets_backend": [
            "cloudflare/static/src/components/analytics/analytics.js",
            "cloudflare/static/src/components/analytics/analytics.xml",
        ],
        # Run by tests/test_analytics_hoot.py via browser_js(); /web/tests builds its bundle from web.assets_backend, which already
        # holds the component source.
        "web.assets_unit_tests": [
            "cloudflare/static/tests/analytics.test.js",
        ],
        "web.assets_tests": [
            "cloudflare/static/tests/tours/ip_ban_tour.js",
            "cloudflare/static/tests/tours/purge_wizard_tour.js",
            "cloudflare/static/tests/tours/waf_rule_tour.js",
            "cloudflare/static/tests/tours/zone_settings_tour.js",
        ],
    },
    "post_init_hook": "post_init_hook",
    "installable": True,
    "application": False,
}
