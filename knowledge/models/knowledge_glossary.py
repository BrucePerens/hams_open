# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright © Bruce Perens K6BP.
"""The site-wide glossary links: the one place a page asks "link the glossary words in this HTML" (docs/stories/glossary_links.md)."""
import itertools

from markupsafe import Markup

from odoo import api, models

from ..glossary_linker import GlossaryLinker

_LINKERS = {}  # database name -> (fingerprint, GlossaryLinker or None)


# [@ANCHOR: knowledge:glossary_provider_class]
class KnowledgeGlossary(models.AbstractModel):
    """The glossary words of the site's pages. This module holds the machinery only; a module that owns glossary data (ham_training)
    inherits this model and answers `_rows()`. With no such module nothing is linked."""

    _name = "knowledge.glossary"
    _description = "Site-wide glossary links"

    # [@ANCHOR: knowledge:glossary_provider_rows]
    def _rows(self):
        """[(name, definition, alias_for)] of the glossary entries that pages link, first row of a name winning. None here."""
        return []

    # [@ANCHOR: knowledge:glossary_provider_fingerprint]
    def _fingerprint(self):
        """Anything that changes whenever the rows do (a count and the latest write date, say): the linker built from the rows is kept
        until this changes, so a page costs one cheap query and not a rebuild of the whole index."""
        return ()

    # [@ANCHOR: knowledge:glossary_provider_linker]
    def _linker(self):
        """The GlossaryLinker for the current rows (None when there are none), kept per database and process while `_fingerprint` is the same."""
        key = self.env.cr.dbname
        fingerprint = self._fingerprint()
        kept = _LINKERS.get(key)
        if kept is None or kept[0] != fingerprint:
            rows = self._rows()
            kept = _LINKERS[key] = (fingerprint, GlossaryLinker(rows) if rows else None)
        return kept[1]

    # [@ANCHOR: knowledge:glossary_provider_link]
    # Verified by [@ANCHOR: test_glossary_provider_links_and_is_empty_without_data]
    @api.private
    def link(self, html_text, prefix="glossary-def-"):
        """`html_text` with its glossary words linked (see glossary_linker.GlossaryLinker.link); unchanged when there is no glossary."""
        linker = self.env["knowledge.glossary"]._linker()
        return linker.link(html_text, prefix) if linker else html_text


# [@ANCHOR: knowledge:glossary_qweb_class]
class IrQweb(models.AbstractModel):
    _inherit = "ir.qweb"

    # [@ANCHOR: knowledge:glossary_qweb_helper]
    # Verified by [@ANCHOR: test_glossary_qweb_helper_links_a_template_body]
    def _prepare_environment(self, values):
        """Every template can call `hams_glossary_link(html)`, which links the glossary words of that HTML (each call gets its own
        definition ids), and wrap a body in `<t t-call="knowledge.glossary_linked">...</t>`."""
        irqweb = super()._prepare_environment(values)
        if "hams_glossary_link" not in values:
            glossary = irqweb.env["knowledge.glossary"]
            counter = itertools.count(1)
            values["hams_glossary_link"] = lambda html_text: Markup(
                glossary.link(html_text, "glossary-def-%d-" % next(counter)) if html_text else "")
        return irqweb
