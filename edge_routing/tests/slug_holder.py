# SPDX-License-Identifier: AGPL-3.0-or-later
"""A test helper: a custom domain's target slug must be held by a site, so tests that map a domain make a site first."""


# [@ANCHOR: edge_routing:test_slug_holder]
# Tests [@ANCHOR: edge_routing:COMM_domain_slugs_in_use]
def slug_holder(env, slug="domain-target"):
    """Create a member holding `slug` and return the slug as stored (the mixin may have numbered it)."""
    user = env["res.users"].create(
        {"name": "Slug holder %s" % slug, "login": "%s@slug-holder.example" % slug, "website_slug": slug}
    )
    return user.website_slug
