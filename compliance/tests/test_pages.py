# -*- coding: utf-8 -*-
# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
from odoo.tests.common import tagged
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase, HamsHttpCase
from lxml import etree
from .glossary_text_check import check_glossary_leaves_text_alone
import re


@tagged("post_install", "-at_install")
class TestCompliancePages(HamsTransactionCase):

    def test_compliance_documents_are_listed_by_sequence(self):
        """The /compliance index lists documents in their sequence, not in creation order."""
        # Tests [@ANCHOR: COMM_compliance_index_route]
        documents = self.env["compliance.document"]
        later = documents.create({"name": "Order test later", "sequence": -1})
        earlier = documents.create({"name": "Order test earlier", "sequence": -2})
        found = documents.search([("name", "like", "Order test")])
        self.assertEqual(found.ids, [earlier.id, later.id])

    def test_pages_presence(self):
        """Verify that legal pages are created."""
        # [@ANCHOR: COMM_test_compliance_pages_presence]

        # Tests [@ANCHOR: COMM_compliance_privacy_policy_template]

        # Tests [@ANCHOR: COMM_compliance_cookie_policy_template]

        # Tests [@ANCHOR: COMM_compliance_terms_of_service_template]

        # Tests [@ANCHOR: COMM_story_automatic_legal_pages]
        urls = ["/privacy", "/cookie-policy", "/terms", "/accessibility"]
        pages = self.env["website.page"].search([("url", "in", urls)], limit=1000)
        found_urls = pages.mapped("url")
        for url in urls:
            msg = f"[!] DIAGNOSTIC FOR AI: Page for {url} should exist in \'website.page\'. Check compliance/data/legal_pages_data.xml for missing records."
            self.assertIn(url, found_urls, msg)

        # These website.page records need a "name" field (legal_pages_data.xml must set one). Odoo's own
        # generic site search (website/controllers/main.py's autocomplete, when
        # search_type='all') sorts combined results with `r.get('name', '')`,
        # which crashes with a TypeError ('<' not supported between 'bool' and
        # 'str') the moment any record in the mix has name=False rather than a
        # missing key -- exactly what an unset Char field on a real record looks
        # like. A page missing here doesn't just render blank, it can crash
        # site search for every visitor.
        for page in pages:
            msg = f"[!] DIAGNOSTIC FOR AI: website.page for {page.url} has no name set. This crashes Odoo's generic site search (TypeError sorting bool vs str) the moment it's a search result. Set a name in compliance/data/legal_pages_data.xml."
            self.assertTrue(page.name, msg)

        # Non-Destructive Mandate check:
        # Only check our own pages if they are NOT shadowed by custom ones.
        for page in pages:
            if (
                page.view_id
                and page.view_id.key
                and page.view_id.key.startswith("compliance.compliance_")
            ):
                # If there's another page for the same URL and SAME WEBSITE scope that isn't ours,
                # our page should be UNPUBLISHED. Otherwise it should be
                # published.
                other_page = pages.filtered(
                    lambda p: (
                        p.url == page.url
                        and p.website_id == page.website_id
                        and p.view_id
                        and p.view_id.key
                        and not p.view_id.key.startswith("compliance.compliance_")
                    )
                )
                if other_page:
                    msg = f"[!] DIAGNOSTIC FOR AI: Boilerplate page for {page.url} should be unpublished because a custom one exists in the same scope. Check compliance/hooks.py logic."
                    self.assertFalse(page.is_published, msg)
                else:
                    msg = f"[!] DIAGNOSTIC FOR AI: Boilerplate page for {page.url} should be published since no custom one exists in the same scope. Check compliance/hooks.py logic."
                    self.assertTrue(page.is_published, msg)
            else:
                msg = f"[!] DIAGNOSTIC FOR AI: Custom page for {page.url} should be published."
                self.assertTrue(page.is_published, msg)


@tagged("post_install", "-at_install")
class TestCompliancePagesHttp(HamsHttpCase):

    def test_pages_reachable(self):
        """Verify that legal pages are reachable via HTTP."""
        # Tests [@ANCHOR: COMM_compliance_privacy_policy_template]

        # Tests [@ANCHOR: COMM_compliance_cookie_policy_template]

        # Tests [@ANCHOR: COMM_compliance_terms_of_service_template]

        # Tests [@ANCHOR: COMM_story_automatic_legal_pages]
        response = self.url_open("/privacy")
        msg_status = f"[!] DIAGNOSTIC FOR AI: Page /privacy should be reachable (200 OK). Got {response.status_code}. Ensure the website.page record is published."
        self.assertEqual(response.status_code, 200, msg_status)
        msg_text = "[!] DIAGNOSTIC FOR AI: Page /privacy should contain boilerplate content. Check the rendering."
        self.assertTrue(bool(re.search(r"Policy|Terms", response.text)), msg_text)

        response = self.url_open("/cookie-policy")
        msg_status = f"[!] DIAGNOSTIC FOR AI: Page /cookie-policy should be reachable (200 OK). Got {response.status_code}. Ensure the website.page record is published."
        self.assertEqual(response.status_code, 200, msg_status)
        msg_text = "[!] DIAGNOSTIC FOR AI: Page /cookie-policy should contain boilerplate content. Check the rendering."
        self.assertTrue(bool(re.search(r"Policy|Terms", response.text)), msg_text)

        response = self.url_open("/terms")
        msg_status = f"[!] DIAGNOSTIC FOR AI: Page /terms should be reachable (200 OK). Got {response.status_code}. Ensure the website.page record is published."
        self.assertEqual(response.status_code, 200, msg_status)
        msg_text = "[!] DIAGNOSTIC FOR AI: Page /terms should contain boilerplate content. Check the rendering."
        self.assertTrue(bool(re.search(r"Policy|Terms", response.text)), msg_text)

        response = self.url_open("/accessibility")
        msg_status = f"[!] DIAGNOSTIC FOR AI: Page /accessibility should be reachable (200 OK). Got {response.status_code}. Ensure the website.page record is published."
        self.assertEqual(response.status_code, 200, msg_status)
        msg_text = "[!] DIAGNOSTIC FOR AI: Page /accessibility should contain boilerplate content. Check the rendering."
        self.assertTrue(bool(re.search(r"Policy|Terms", response.text)), msg_text)
        # The display and reading choices section is supplied by a theme that has the panel (theme_hams; tested there), so
        # compliance itself only promises the contact section.
        self.assertIn("Feedback", response.text, "The accessibility statement should say how to send feedback")

    def test_generic_site_search_does_not_crash_on_legal_pages(self):
        # /website/search?search=forum&order=name+asc
        # (Odoo's generic site search, search_type='all') throws an unhandled
        # 500 -- TypeError: '<' not supported between instances of 'bool' and
        # 'str' -- in odoo/addons/website/controllers/main.py's autocomplete,
        # sorting combined results by `r.get('name', '')`. Root cause: the
        # /privacy, /cookie-policy, /terms, and /accessibility website.page
        # records without a `name` sort as name=False against
        # every other result's string name. Reproduces the exact request path
        # that crashes then, using search terms that should surface these pages.
        for term in ("privacy", "terms", "cookie", "accessibility"):
            response = self.url_open(f"/website/search?search={term}&order=name+asc")
            msg = f"[!] DIAGNOSTIC FOR AI: Generic site search for '{term}' returned {response.status_code}, expected 200. A website.page (or any other searchable record) with an unset name field crashes this route's sort."
            self.assertEqual(response.status_code, 200, msg)

    def test_protects_hams_page_reachable_and_registered(self):
        """
        The new central "How Hams.com Protects Hams" page must resolve
        publicly (no login required) and be registered in the shared
        compliance.document registry so it surfaces via /compliance, the
        same as Privacy/Terms/LoTW Trust/Transmitter Safety/etc. Also
        checks it actually links to the two existing, real trust pages
        rather than re-explaining them (this page is meant to be a central
        index, not a duplicate).
        """
        # Tests [@ANCHOR: compliance:protects_hams_page]
        response = self.url_open("/protects-hams")
        msg_status = f"[!] DIAGNOSTIC FOR AI: Page /protects-hams should be reachable (200 OK). Got {response.status_code}."
        self.assertEqual(response.status_code, 200, msg_status)
        self.assertIn("How Hams.com Protects Hams", response.text)
        self.assertIn('href="/lotw-trust"', response.text)
        self.assertIn('href="/transmitter-safety"', response.text)
        self.assertIn('href="/relay/source"', response.text)

        public_uid = self.env.ref("base.public_user").id
        registered_urls = (
            self.env["compliance.document"]
            .with_user(public_uid)
            .search([])
            .mapped("url")
        )
        self.assertIn("/protects-hams", registered_urls)
        self.assertIn('href="/backup-policy"', response.text)

    def test_backup_policy_page_reachable_and_registered(self):
        """
        The Backup and Data Resilience Policy page must resolve publicly (no
        login required), be registered in the shared compliance.document
        registry the same as every other legal/trust page, and actually
        name the real ARRL ransomware incident it exists to contrast against
        -- this page's whole purpose is a checkable claim, not a vague
        reassurance.
        """
        # Tests [@ANCHOR: compliance:backup_policy_page]
        response = self.url_open("/backup-policy")
        msg_status = f"[!] DIAGNOSTIC FOR AI: Page /backup-policy should be reachable (200 OK). Got {response.status_code}."
        self.assertEqual(response.status_code, 200, msg_status)
        # The template wraps its paragraph in the XML, so "American Radio Relay League" is split across a line break
        # and a run of indentation in the served HTML; a browser shows one space. Compare the text a reader sees.
        visible = " ".join(response.text.split())
        self.assertIn("Backup and Data Resilience Policy", visible)
        self.assertIn("American Radio Relay League", visible)
        self.assertIn("$1 million", visible)
        self.assertIn('href="/protects-hams"', response.text)

        public_uid = self.env.ref("base.public_user").id
        registered_urls = (
            self.env["compliance.document"]
            .with_user(public_uid)
            .search([])
            .mapped("url")
        )
        self.assertIn("/backup-policy", registered_urls)

    def test_certification_authority_page_reachable_and_registered(self):
        """The CA explanation resolves publicly, leads with the name-constraint limit, and is listed in /compliance."""
        # Tests [@ANCHOR: compliance:certification_authority_page]
        response = self.url_open("/compliance/certification-authority")
        self.assertEqual(response.status_code, 200)
        visible = " ".join(response.text.split())
        self.assertIn("Our Certification Authority", visible)
        self.assertIn("hard-limited", visible)
        self.assertIn("safe to accept our root certificate", visible)
        self.assertIn("Google", visible)
        self.assertIn("A TLS certificate is not permission to transmit", visible)
        self.assertIn("Relay issuer key credential", visible)
        self.assertNotIn("Capability root credential", visible)
        self.assertIn("Identity issuing key credential", visible)
        self.assertIn("Relay issuing key credential", visible)
        # The permitted names the page states are the ones the CA actually carries.
        for name in ("hams.com", ".local", ".lan", ".home.arpa", ".internal", "10.0.0.0/8", "192.168.0.0/16", "fe80::/10"):
            self.assertIn(name, visible)
        public_uid = self.env.ref("base.public_user").id
        registered_urls = self.env["compliance.document"].with_user(public_uid).search([]).mapped("url")
        self.assertIn("/compliance/certification-authority", registered_urls)

    def test_intellectual_property_page_reachable_and_registered(self):
        """The patent-filing and open-source page resolves publicly with its three sections and is listed in /compliance."""
        # Tests [@ANCHOR: compliance:intellectual_property_page]
        response = self.url_open("/intellectual-property")
        self.assertEqual(response.status_code, 200)
        visible = " ".join(response.text.split())
        self.assertIn("Intellectual Property: Filed Patent Applications and Open Source Publication", visible)
        self.assertIn("Filed provisional patent applications (serial numbers)", visible)
        self.assertIn("Awareness of third-party patent activity", visible)
        self.assertIn("Open source publication", visible)
        # Provisionals filed after September are listed too (the 12-03 filings), and the count text matches the rows.
        self.assertIn("64/211,353", visible)
        self.assertIn("64/210,921", visible)
        self.assertIn("64/210,901", visible)
        self.assertIn("All 66 provisional applications above", visible)
        self.assertEqual(response.text.count("<td>64/"), 66)
        # The three design applications filed 2026-12-04 are listed in their own section, under 35 U.S.C. 171.
        self.assertIn("Filed design patent applications", visible)
        self.assertIn("35 U.S.C. § 171", visible)
        for serial in ("30/095,523", "30/095,528", "30/095,536"):
            self.assertIn(serial, visible)
        self.assertEqual(visible.count("Display screen or portion thereof with graphical user interface"), 4)  # intro sentence + three rows
        self.assertEqual(response.text.count("<td>30/"), 3)
        for text in ("console waterfall band", "Operate screen", "callsign column strip"):
            self.assertIn(text, visible)
        # Only serials, titles, dates, entity status and customer number are public: no docket, confirmation or payment data.
        for text in ("HAMS-PROV", "Transaction ID", "Card/", "Patent Center #"):
            self.assertNotIn(text, visible)
        public_uid = self.env.ref("base.public_user").id
        registered_urls = self.env["compliance.document"].with_user(public_uid).search([]).mapped("url")
        self.assertIn("/intellectual-property", registered_urls)
        self.assertIn("design", self.env.ref("compliance.doc_intellectual_property").description)

    def test_child_protection_page_reachable_and_registered(self):
        """The children's protection page resolves publicly with its guardian, suspension and 18-year sections and is listed in /compliance."""
        # Tests [@ANCHOR: compliance:child_protection_page]
        response = self.url_open("/child-protection")
        self.assertEqual(response.status_code, 200)
        visible = " ".join(response.text.split())
        self.assertIn("How We Protect Children", visible)
        self.assertIn("How a guardian agrees", visible)
        self.assertIn("If a guardian goes away", visible)
        self.assertIn("Dates of birth", visible)
        public_uid = self.env.ref("base.public_user").id
        registered_urls = self.env["compliance.document"].with_user(public_uid).search([]).mapped("url")
        self.assertIn("/child-protection", registered_urls)

    def test_blind_low_vision_page_reachable_and_registered(self):
        """The blind and low-vision page resolves publicly with its colour-vision and "what has not been done" sections and is listed in /compliance."""
        # Tests [@ANCHOR: compliance:blind_low_vision_page]
        response = self.url_open("/blind-low-vision")
        self.assertEqual(response.status_code, 200)
        visible = " ".join(response.text.split())
        self.assertIn("How We Serve Blind and Low-Vision Members", visible)
        self.assertIn("Colour vision", visible)
        self.assertNotIn("screen-reader layout", visible)
        self.assertIn("What has not been done", visible)
        public_uid = self.env.ref("base.public_user").id
        registered_urls = self.env["compliance.document"].with_user(public_uid).search([]).mapped("url")
        self.assertIn("/blind-low-vision", registered_urls)

    def _dmca_visible(self):
        response = self.url_open("/compliance/dmca")
        self.assertEqual(response.status_code, 200)
        return response, " ".join(response.text.split())

    def test_dmca_page_reads_registration_and_company_contact(self):
        """The DMCA page shows the registration number and agent name from system parameters and the contact from the company record."""
        # Tests [@ANCHOR: compliance:dmca_page]
        # Tests [@ANCHOR: compliance:dmca_page_route]
        company = self.env["res.company"].search([], limit=1)
        state = self.env["res.country.state"].search([("country_id.code", "=", "US"), ("code", "=", "CA")], limit=1)
        company.write({"street": "Box 1234", "city": "Testville", "zip": "90001-1234", "state_id": state.id,
                       "phone": "+1 555-010-0199", "email": "agent@example.test"})
        params = self.env["ir.config_parameter"]
        params.set_param("compliance.dmca_registration_number", "DMCA-TEST-4242")
        params.set_param("compliance.dmca_agent_name", "Example Radio LLC")
        response, visible = self._dmca_visible()
        self.assertIn("DMCA Notice and Designated Agent", visible)
        self.assertIn("DMCA-TEST-4242", visible)
        self.assertIn("Example Radio LLC", visible)
        self.assertIn("Attn:</strong> Copyright Agent", visible)
        self.assertIn("Box 1234, Testville, CA 90001-1234", visible)
        self.assertIn("+1 555-010-0199", visible)
        self.assertIn("agent@example.test", visible)
        self.assertNotIn("No designated agent is registered yet", visible)
        # The statute's elements, the counter-notice, the false-notice warning and the repeat-infringer policy are all present.
        for text in ("512(c)(3)", "under penalty of perjury", "good faith", "512(g)(3)", "10 and no later than 14 business days",
                     "512(f)", "We close the accounts of people who repeatedly infringe"):
            self.assertIn(text, visible)

    def test_dmca_page_without_registration_says_none_registered(self):
        """With no registration number set (any other site running this code) the page says no designated agent is registered, and invents no number."""
        # Tests [@ANCHOR: compliance:dmca_page]
        params = self.env["ir.config_parameter"]
        params.set_param("compliance.dmca_registration_number", "")
        params.set_param("compliance.dmca_agent_name", "")
        response, visible = self._dmca_visible()
        self.assertIn("No designated agent is registered yet", visible)
        self.assertNotIn("DMCA-", visible)
        self.assertNotIn("registration number:", visible)

    def test_dmca_page_listed_in_compliance_index(self):
        """The DMCA page is registered in the compliance document registry and linked from /compliance."""
        # Tests [@ANCHOR: compliance:dmca_page]
        public_uid = self.env.ref("base.public_user").id
        registered_urls = self.env["compliance.document"].with_user(public_uid).search([]).mapped("url")
        self.assertIn("/compliance/dmca", registered_urls)
        response = self.url_open("/compliance")
        self.assertEqual(response.status_code, 200)
        self.assertIn('href="/compliance/dmca"', response.text)

    # Tests [@ANCHOR: compliance_main_compliance_controller]
    def test_compliance_index_route_lists_only_active_documents(self):
        """Verify the actual /compliance HTTP route, not just its template."""
        # Tests [@ANCHOR: COMM_compliance_index_route]
        svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
            "compliance.user_compliance_service"
        )
        Document = self.env["compliance.document"].with_user(svc_uid)
        active_doc = Document.create(
            {"name": "Active Disclosure Doc XYZ", "url": "/active-doc-xyz"}
        )
        inactive_doc = Document.create(
            {
                "name": "Inactive Disclosure Doc XYZ",
                "url": "/inactive-doc-xyz",
                "active": False,
            }
        )
        response = self.url_open("/compliance")
        msg_status = f"[!] DIAGNOSTIC FOR AI: /compliance should be reachable (200 OK). Got {response.status_code}."
        self.assertEqual(response.status_code, 200, msg_status)
        self.assertIn(
            active_doc.name,
            response.text,
            "[!] DIAGNOSTIC FOR AI: /compliance should list active compliance.document records.",
        )
        self.assertNotIn(
            inactive_doc.name,
            response.text,
            "[!] DIAGNOSTIC FOR AI: /compliance should NOT list inactive (active=False) compliance.document records -- the controller's domain filters on active=True.",
        )

    def test_pages_content(self):
        """Verify that legal pages contain the expected boilerplate content."""
        # [@ANCHOR: COMM_test_compliance_pages_content]

        # Tests [@ANCHOR: COMM_compliance_privacy_policy_template]

        # Tests [@ANCHOR: COMM_compliance_cookie_policy_template]

        # Tests [@ANCHOR: COMM_compliance_terms_of_service_template]

        # Tests [@ANCHOR: COMM_story_automatic_legal_pages]
        # These are the generic templates this module ships, so each is read as the module's own
        # arch (arch_db), not the combined arch. A site module may legitimately replace the
        # template's draft notice and date with its own published wording by inheriting the view
        # (ham_init does, for hams.com's published pages); that must not make this check read
        # the site's wording instead of the template's.
        # /privacy
        view = self.env.ref("compliance.compliance_privacy_policy_template")
        arch_node = etree.fromstring(view.arch_db)
        self.assertIsNotNone(arch_node)
        arch_str = etree.tostring(arch_node, encoding="unicode")
        normalized_arch = re.sub(r"\s+", " ", arch_str)
        self.assertIn(
            "Disclaimer: This document is provided",
            normalized_arch,
            "[!] DIAGNOSTIC FOR AI: Template compliance.compliance_privacy_policy_template is missing mandatory default version warning.",
        )
        self.assertIn(
            "Please consult with legal counsel",
            normalized_arch,
            "[!] DIAGNOSTIC FOR AI: Template compliance.compliance_privacy_policy_template is missing mandatory legal disclaimer.",
        )
        self.assertIn(
            "Last Updated:",
            normalized_arch,
            "[!] DIAGNOSTIC FOR AI: Template compliance.compliance_privacy_policy_template is missing 'Last Updated:' text.",
        )

        # /cookie-policy
        view = self.env.ref("compliance.compliance_cookie_policy_template")
        arch_node = etree.fromstring(view.arch_db)
        self.assertIsNotNone(arch_node)
        arch_str = etree.tostring(arch_node, encoding="unicode")
        normalized_arch = re.sub(r"\s+", " ", arch_str)
        self.assertIn(
            "Disclaimer: This document is provided",
            normalized_arch,
            "[!] DIAGNOSTIC FOR AI: Template compliance.compliance_cookie_policy_template is missing mandatory default version warning.",
        )
        self.assertIn(
            "Please consult with legal counsel",
            normalized_arch,
            "[!] DIAGNOSTIC FOR AI: Template compliance.compliance_cookie_policy_template is missing mandatory legal disclaimer.",
        )
        self.assertIn(
            "Last Updated:",
            normalized_arch,
            "[!] DIAGNOSTIC FOR AI: Template compliance.compliance_cookie_policy_template is missing 'Last Updated:' text.",
        )

        # /terms
        view = self.env.ref("compliance.compliance_terms_of_service_template")
        arch_node = etree.fromstring(view.arch_db)
        self.assertIsNotNone(arch_node)
        arch_str = etree.tostring(arch_node, encoding="unicode")
        normalized_arch = re.sub(r"\s+", " ", arch_str)
        self.assertIn(
            "Disclaimer: This document is provided",
            normalized_arch,
            "[!] DIAGNOSTIC FOR AI: Template compliance.compliance_terms_of_service_template is missing mandatory default version warning.",
        )
        self.assertIn(
            "Please consult with legal counsel",
            normalized_arch,
            "[!] DIAGNOSTIC FOR AI: Template compliance.compliance_terms_of_service_template is missing mandatory legal disclaimer.",
        )
        self.assertIn(
            "Last Updated:",
            normalized_arch,
            "[!] DIAGNOSTIC FOR AI: Template compliance.compliance_terms_of_service_template is missing 'Last Updated:' text.",
        )

        # Tests [@ANCHOR: COMM_compliance_accessibility_statement_template]
        # /accessibility
        view = self.env.ref("compliance.compliance_accessibility_statement_template")
        arch_node = etree.fromstring(view.arch_db)
        self.assertIsNotNone(arch_node)
        arch_str = etree.tostring(arch_node, encoding="unicode")
        normalized_arch = re.sub(r"\s+", " ", arch_str)
        self.assertIn(
            "Last Updated:",
            normalized_arch,
            "[!] DIAGNOSTIC FOR AI: Template compliance.compliance_accessibility_statement_template is missing 'Last Updated:' text.",
        )

    def test_compliance_index_view(self):
        """Verify that the compliance index template renders correctly."""
        # [@ANCHOR: COMM_test_compliance_index_view]
        view = self.env.ref("compliance.compliance_index_template")
        # Tests [@ANCHOR: COMM_compliance_index_route]
        arch_node = view._get_combined_arch()
        self.assertIsNotNone(arch_node)
        arch_str = etree.tostring(arch_node, encoding="unicode")
        normalized_arch = re.sub(r"\s+", " ", arch_str)
        msg = "[!] DIAGNOSTIC FOR AI: compliance_index_template missing title."
        self.assertIn("Regulatory Compliance &amp; Policies", normalized_arch, msg)


@tagged("post_install", "-at_install")
class TestCookiesBarName(HamsHttpCase):
    def test_cookies_bar_dialog_has_an_accessible_name(self):
        # [@ANCHOR: COMM_test_cookies_bar_has_a_name]
        # Tests [@ANCHOR: COMM_compliance_cookies_bar_name]
        response = self.url_open("/")
        self.assertEqual(response.status_code, 200)
        tree = etree.HTML(response.content)
        bars = tree.xpath("//div[contains(concat(' ', normalize-space(@class), ' '), ' o_cookies_discrete ')]")
        self.assertEqual(len(bars), 1, "setup sanity check: the cookie bar must be on the page.")
        self.assertEqual(bars[0].get("role"), "dialog")
        self.assertEqual(bars[0].get("aria-label"), "Cookie preferences")


@tagged("post_install", "-at_install")
class TestAccessibilityStatementPanelSlot(HamsTransactionCase):
    def test_statement_itself_does_not_describe_a_panel_it_cannot_provide(self):
        # [@ANCHOR: COMM_test_accessibility_statement_has_no_theme_only_panel_text]
        # Tests [@ANCHOR: COMM_compliance_accessibility_display_slot]
        # The panel exists only in theme_hams, so compliance's own template (before any inheriting view) leaves an empty
        # slot for it. A site without that theme must not be told about a "Display and reading" panel.
        view = self.env.ref("compliance.compliance_accessibility_statement_template")
        arch = view.arch_db
        self.assertNotIn("Display and reading", arch)
        self.assertNotIn("Display and Reading", arch)
        self.assertIn('id="accessibility_display_choices"', arch)
        self.assertIn("3. Feedback", arch)


@tagged("post_install", "-at_install")
class TestLegalPagesLinkGlossaryWords(HamsHttpCase):
    """Glossary words in the legal pages get hover definitions; the legal text itself never changes."""

    # [@ANCHOR: test_legal_pages_link_glossary_words_and_keep_their_text]
    def test_privacy_cookie_and_terms_pages_link_words_and_keep_their_text(self):
        # Tests [@ANCHOR: compliance:glossary_text_check]
        # Tests [@ANCHOR: compliance:glossary_page_text]
        # Tests [@ANCHOR: COMM_compliance_privacy_policy_template]
        # Tests [@ANCHOR: COMM_compliance_cookie_policy_template]
        # Tests [@ANCHOR: COMM_compliance_terms_of_service_template]
        for url, word in (("/privacy", "personal information"), ("/cookie-policy", "cookies"), ("/terms", "content")):
            with self.subTest(url=url):
                check_glossary_leaves_text_alone(self, url, word)

    def test_statement_names_wcag_22_and_says_no_screen_reader_user_has_tested_the_site(self):
        # Tests [@ANCHOR: COMM_compliance_accessibility_statement_template]
        # The statement follows docs/compliance/ACCESSIBILITY_CONFORMANCE_REPORT.md: WCAG 2.2, its known failures, and no claim of
        # testing by people who use assistive technology, which has not happened.
        view = self.env.ref("compliance.compliance_accessibility_statement_template")
        text = re.sub(r"\s+", " ", re.sub(r"<[^>]+>", " ", view.arch_db))
        self.assertIn("partially conformant with WCAG 2.2 level AA", text)
        self.assertNotIn("WCAG 2.1", text)
        self.assertIn("ACCESSIBILITY_CONFORMANCE_REPORT", text)
        self.assertIn("No person who uses a screen reader", text)
        self.assertIn("Where the site does not yet meet Level A or AA", text)
