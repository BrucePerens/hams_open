{
    "name": "Knowledge",
    "summary": "Hierarchical documentation and knowledge-base system",
    "description": """
A clean-room, open-source implementation of a hierarchical documentation
system for Odoo Community. Provides API interoperability for the
knowledge.article model. Includes frontend search, feedback, and dynamic TOC.
    """,
    "author": "Bruce Perens K6BP",
    "website": "https://perens.com",
    "category": "Website",
    "version": "1.3",
    "license": "AGPL-3",
    "depends": [
        "base",
        "web",
        "mail",
        "website",
        "zero_sudo",
    ],
    # rate_limit.py reads the Redis pool of distributed_redis_cache, which itself depends on knowledge (through
    # daemon_key_manager): a real 'depends' entry would close that loop.
    "depends_cycle": ["distributed_redis_cache"],
    "external_dependencies": {
        "python": ["markdown", "redis"],
    },
    "data": [
        "security/knowledge_security.xml",
        "security/ir.model.access.csv",
        "views/knowledge_article_views.xml",
        "views/knowledge_article_templates.xml",
        "data/procedures.xml",
    ],
    "knowledge_docs": [
        {
            "path": "README.md",
            "name": "Knowledge: Developer Guide",
            "icon": "🛠️",
            "category": "workspace",
        },
        {
            "path": "data/documentation.html",
            "name": "Knowledge: User Guide",
            "icon": "📖",
            "category": "workspace",
        },
        {
            "path": "docs/journeys/admin_managing_articles.md",
            "name": "Journey: Administrator Managing Articles",
            "icon": "🚀",
            "category": "workspace",
        },
        {
            "path": "docs/journeys/developer_doc_integration.md",
            "name": "Journey: Developer Integrating Documentation",
            "icon": "💻",
            "category": "workspace",
        },
        {
            "path": "docs/journeys/user_browsing_journey.md",
            "name": "Journey: User Browsing the Manual",
            "icon": "👤",
            "category": "workspace",
        },
        {
            "path": "docs/stories/article_view.md",
            "name": "Story: Viewing Manual Articles",
            "icon": "📄",
            "category": "workspace",
        },
        {
            "path": "docs/stories/backend_views.md",
            "name": "Story: Backend Management Views",
            "icon": "⚙️",
            "category": "workspace",
        },
        {
            "path": "docs/stories/doc_installation.md",
            "name": "Story: Automated Documentation Installation",
            "icon": "📦",
            "category": "workspace",
        },
        {
            "path": "docs/stories/feedback.md",
            "name": "Story: Article Feedback",
            "icon": "💬",
            "category": "workspace",
        },
        {
            "path": "docs/stories/help_member_only.md",
            "name": "Story: Help Shows Only User Manuals",
            "icon": "📚",
            "category": "workspace",
        },
        {
            "path": "docs/stories/glossary_links.md",
            "name": "Story: Glossary Words Link to the Glossary",
            "icon": "📖",
            "category": "workspace",
        },
        {
            "path": "docs/stories/hierarchy.md",
            "name": "Story: Article Hierarchy Integrity",
            "icon": "🌲",
            "category": "workspace",
        },
        {
            "path": "docs/stories/search.md",
            "name": "Story: Searching the Manual",
            "icon": "🔍",
            "category": "workspace",
        },
        {
            "path": "docs/stories/toc.md",
            "name": "Story: Dynamic Table of Contents",
            "icon": "📋",
            "category": "workspace",
        },
        {
            "path": "docs/stories/url_generation.md",
            "name": "Story: Dynamic URL Generation",
            "icon": "🔗",
            "category": "workspace",
        },
    ],
    "assets": {
        "web.assets_frontend": [
            "knowledge/static/src/js/manual_toc.js",
            "knowledge/static/src/js/glossary_tooltip.js",
            "knowledge/static/src/js/glossary_page.js",
            "knowledge/static/src/scss/glossary.scss",
        ],
        "web.assets_tests": [
            "knowledge/static/tests/tours/manual_feedback_tour.js",
            "knowledge/static/tests/tours/manual_search_tour.js",
            "knowledge/static/tests/tours/manual_toc_tour.js",
            "knowledge/static/tests/tours/manual_basic_browsing_tour.js",
        ],
        # Run by tests/test_knowledge_hoot.py via browser_js().
        "web.assets_unit_tests": [
            # manual_toc.js also has to be listed here, not just in
            # web.assets_frontend above: /web/tests's own
            # assets_unit_tests_setup bundle only ('include's)
            # web.assets_backend, never web.assets_frontend -- same gap
            # hams_com/ham_shack/__manifest__.py's own sdr_spectrum.js
            # comment documents for the identical reason.
            "knowledge/static/src/js/manual_toc.js",
            "knowledge/static/tests/manual_toc.test.js",
            "knowledge/static/src/js/glossary_tooltip.js",
            "knowledge/static/tests/glossary_tooltip.test.js",
        ],
    },
    "installable": True,
    "application": True,
}
