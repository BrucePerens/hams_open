/** @odoo-module **/
/**
 * Copyright © Bruce Perens K6BP.
 * SPDX-License-Identifier: AGPL-3.0-or-later
 **/
import { Interaction } from "@web/public/interaction";
import { registry } from "@web/core/registry";
import { installGlossaryTooltips } from "@knowledge/js/glossary_tooltip";

/** Starts the hover / focus / tap definitions once on a page's <main> when the page has glossary words
 * (knowledge/glossary_linker.py marks them up). The lesson player, which has its own root, installs its own. */
// [@ANCHOR: knowledge:glossary_page_interaction]
// Verified by [@ANCHOR: test_glossary_page_interaction_is_in_the_frontend_bundle]
export class GlossaryPage extends Interaction {
    static selector = "main";

    setup() {
        this.tooltips = null;
    }

    start() {
        if (this.el.querySelector(".glossary-term[aria-describedby]")) {
            this.tooltips = installGlossaryTooltips(this.el);
        }
    }

    destroy() {
        if (this.tooltips) {
            this.tooltips.destroy();
        }
    }
}

registry.category("public.interactions").add("knowledge.glossary_page", GlossaryPage);
