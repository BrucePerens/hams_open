# SPDX-License-Identifier: AGPL-3.0-or-later
"""Content of one website must not show on another.

Odoo shows a record whose website is empty on EVERY website. On the main site that is how generic
pages and blogs work; on a tenant website it would publish the main site's pages, blogs and redirects.
While a request is served for a tenant website, the lookups a public visitor can trigger (the page of
a URL, a redirect, the blogs and posts, a record named in a URL) only accept records of that website.

Deliberately NOT done: a blanket search filter on `website.page` or `website.menu`. A new website's
menu points at shared pages (Contact us), and hiding those from every search makes the menu fail to
render for the whole site; here such a link simply answers 404."""

from odoo import api, models
from odoo.fields import Domain
from odoo.addons.zero_sudo import public_rpc


# [@ANCHOR: tenant_sites_scoped_content_tenant_site_access_mixin]
class TenantSiteAccessMixin(models.AbstractModel):
    _name = "tenant.site.access.mixin"
    _description = "A record named in a URL on a tenant website must belong to that website"

    # [@ANCHOR: tenant_sites:COMM_scoped_access]
    # Verified by [@ANCHOR: tenant_sites:COMM_test_scoped_access]
    @public_rpc
    def can_access_from_current_website(self, website_id=False):
        tenant_website_id = self.env["tenant.site.host"]._tenant_request_website_id()
        if not tenant_website_id:
            return super().can_access_from_current_website(website_id=website_id)
        return all(record.website_id.id == tenant_website_id for record in self)


# [@ANCHOR: tenant_sites_scoped_content_tenant_site_scoped_mixin]
class TenantSiteScopedMixin(models.AbstractModel):
    _name = "tenant.site.scoped.mixin"
    _inherit = ["tenant.site.access.mixin"]
    _description = "Search only the tenant website's own records while serving a tenant request"

    # [@ANCHOR: tenant_sites:COMM_scoped_search]
    # Verified by [@ANCHOR: tenant_sites:COMM_test_scoped_search]
    @api.model
    def _search(self, domain, offset=0, limit=None, order=None, **kwargs):
        website_id = self.env["tenant.site.host"]._tenant_request_website_id()
        if website_id:
            domain = Domain(domain) & Domain("website_id", "=", website_id)
        return super()._search(domain, offset=offset, limit=limit, order=order, **kwargs)


# [@ANCHOR: tenant_sites_scoped_content_website_page]
class WebsitePage(models.Model):
    _name = "website.page"
    _inherit = ["website.page", "tenant.site.access.mixin"]

    # [@ANCHOR: tenant_sites:COMM_scoped_page_info]
    # Verified by [@ANCHOR: tenant_sites:COMM_test_scoped_page_info]
    @api.model
    def _get_page_info(self, request):
        """The page of the requested URL. On a tenant website a page that belongs to no website (or
        to another one) is not found; Odoo's own lookup runs first and its answer is held to that."""
        info = super()._get_page_info(request)
        website_id = self.env["tenant.site.host"]._tenant_request_website_id()
        if not info or not website_id:
            return info
        service_pages = self.env["tenant.site.host"]._service_env()["website.page"]
        own = service_pages.search_count([("id", "=", info["id"]), ("website_id", "=", website_id)], limit=1)
        return info if own else None


# [@ANCHOR: tenant_sites_scoped_content_website_rewrite]
class WebsiteRewrite(models.Model):
    _name = "website.rewrite"
    _inherit = ["website.rewrite", "tenant.site.access.mixin"]


# [@ANCHOR: tenant_sites_scoped_content_blog_blog]
class BlogBlog(models.Model):
    _name = "blog.blog"
    _inherit = ["blog.blog", "tenant.site.scoped.mixin"]


# [@ANCHOR: tenant_sites_scoped_content_blog_post]
class BlogPost(models.Model):
    _name = "blog.post"
    _inherit = ["blog.post", "tenant.site.scoped.mixin"]


# [@ANCHOR: tenant_sites_scoped_content_blog_tag]
class BlogTag(models.Model):
    _name = "blog.tag"
    _inherit = ["blog.tag"]

    # [@ANCHOR: tenant_sites:COMM_scoped_tags]
    # Verified by [@ANCHOR: tenant_sites:COMM_test_scoped_tags]
    @api.model
    def _tenant_tag_ids(self, website_id):
        """Ids of the tags used by a post of the website. A tag has no website of its own, and Odoo answers
        /blog/tag/<anything>-<id> with a redirect to the tag's real name, so any id would give away the name of a
        tag that only another website uses."""
        self.env.cr.execute(
            "SELECT DISTINCT rel.blog_tag_id FROM blog_post_blog_tag_rel rel"
            " JOIN blog_post post ON post.id = rel.blog_post_id"
            " JOIN blog_blog blog ON blog.id = post.blog_id WHERE blog.website_id = %s",
            [website_id],
        )
        return [row[0] for row in self.env.cr.fetchall()]

    # [@ANCHOR: tenant_sites:COMM_scoped_tag_exists]
    # Verified by [@ANCHOR: tenant_sites:COMM_test_scoped_tags]
    def exists(self):
        existing = super().exists()
        website_id = self.env["tenant.site.host"]._tenant_request_website_id()
        if not website_id or not existing:
            return existing
        own = set(self._tenant_tag_ids(website_id))
        return existing.filtered(lambda tag: tag.id in own)

    # [@ANCHOR: tenant_sites:COMM_scoped_tag_search]
    # Verified by [@ANCHOR: tenant_sites:COMM_test_scoped_tags]
    @api.model
    def _search(self, domain, offset=0, limit=None, order=None, **kwargs):
        website_id = self.env["tenant.site.host"]._tenant_request_website_id()
        if website_id:
            domain = Domain(domain) & Domain("id", "in", self._tenant_tag_ids(website_id))
        return super()._search(domain, offset=offset, limit=limit, order=order, **kwargs)
