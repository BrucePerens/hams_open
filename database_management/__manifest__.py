# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
{
    "name": "Database Management",
    "summary": "PostgreSQL monitoring, tuning and high-availability tools for Odoo administrators",
    "description": """
Database Management
===================
Database administration tools inside Odoo, for PostgreSQL 13 and later:

* table bloat and dead tuples, with a Vacuum Analyze action and a daily bloat alert;
* slow queries from pg_stat_statements, with an EXPLAIN helper;
* active sessions, with a terminate action;
* index usage, an index advisor and replication status;
* a tuning wizard that reads the server's RAM and cores and applies the settings, or shows the SQL when the
  Odoo database role is not allowed to;
* a high-availability wizard that writes Patroni and PgBouncer configuration (scram-sha-256) for two nodes.

It needs no other Odoo module than base and web_tour. See README.md for the PostgreSQL requirements.
""",
    "author": "Bruce Perens K6BP and contributors",
    "website": "https://github.com/BrucePerens/hams_open/tree/main/database_management",
    "category": "Administration",
    "license": "AGPL-3",
    "version": "1.1",
    "depends": [
        "base",
        "mail",
        "zero_sudo",
        "pager_duty",
        "binary_downloader",
        "web_tour",
    ],
    "data": [
        "security/security.xml",
        "security/ir.model.access.csv",
        "data/cron.xml",
        "views/db_stats_views.xml",
        "views/pg_config_views.xml",
        "views/menu_views.xml",
    ],
    # [@ANCHOR: COMM_db_doc_injection]
    "knowledge_docs": [
        {
            "name": "Database Management Guide",
            "path": "data/documentation.html",
            "icon": "🛢",
            "category": "workspace",
        }
    ],
    "assets": {
        "web.assets_tests": [
            "database_management/static/src/tours/db_bloat_tour.js",
            "database_management/static/src/tours/db_slow_query_tour.js",
        ],
    },
}
