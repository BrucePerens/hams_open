/** @odoo-module **/
/**
 * Copyright © Bruce Perens K6BP.
 * SPDX-License-Identifier: AGPL-3.0-or-later
 **/
import { Interaction } from "@web/public/interaction";
import { registry } from "@web/core/registry";
import { startOnPage } from "@knowledge/js/glossary_tooltip";

/** Starts the hover / focus / tap definitions once on a page's <main> (glossary_tooltip.js `startOnPage`). */
// [@ANCHOR: knowledge:glossary_page_interaction]
// Verified by [@ANCHOR: test_glossary_page_interaction_is_in_the_frontend_bundle]
export class GlossaryPage extends Interaction {
    static selector = "main";

    // [@ANCHOR: knowledge:glossary_page_start]
    start() {
        this.tooltips = startOnPage(this.el);
    }

    // [@ANCHOR: knowledge:glossary_page_destroy]
    destroy() {
        if (this.tooltips) {
            this.tooltips.destroy();
        }
    }
}

registry.category("public.interactions").add("knowledge.glossary_page", GlossaryPage);
