/** @odoo-module **/

import { Interaction } from "@web/public/interaction";
import { registry } from "@web/core/registry";

// One-line headline editor: bold and italic only. The plain text field stays in the form as the fallback
// (no script, or a script error); here it is hidden and kept in step with the editable box. The server
// cleans the markup (user_websites/models/member_html.py sanitize_headline).

// [@ANCHOR: user_websites_js_headline_editor]
export class HeadlineEditor extends Interaction {
    static selector = ".uw-headline-editor";

    // [@ANCHOR: user_websites:headline_editor_start]
    // Verified by [@ANCHOR: user_websites:headline_editor_sync]
    start() {
        this.plain = this.el.querySelector("input[type=text]");
        this.html = this.el.querySelector("[data-uw-he-html]");
        this.area = this.el.querySelector("[data-uw-he-area]");
        this.buttons = this.el.querySelectorAll("[data-uw-he-cmd]");
        if (this.html.value) {
            this.area.innerHTML = this.html.value;
        } else {
            this.area.textContent = this.plain.value;
        }
        this.plain.classList.add("d-none");
        this.plain.required = false; // a hidden required field would block the submit
        this.area.classList.remove("d-none");
        this.buttons.forEach((button) => button.classList.remove("d-none"));
        this.sync();
        this.addListener(this.area, "input", this.sync.bind(this));
        this.addListener(this.area, "keydown", (ev) => {
            if (ev.key === "Enter") {
                ev.preventDefault();
            }
        });
        this.addListener(this.area, "paste", (ev) => {
            ev.preventDefault();
            const text = (ev.clipboardData.getData("text/plain") || "").replace(/\s+/g, " ");
            document.execCommand("insertText", false, text);
        });
        this.buttons.forEach((button) => {
            this.addListener(button, "mousedown", (ev) => ev.preventDefault());
            this.addListener(button, "click", () => {
                this.area.focus();
                document.execCommand(button.dataset.uwHeCmd);
                this.sync();
            });
        });
    }

    // [@ANCHOR: user_websites:headline_editor_sync]
    // Verified by [@ANCHOR: user_websites:headline_editor_sync]
    sync() {
        this.plain.value = this.area.textContent.replace(/\s+/g, " ").trim();
        this.html.value = this.area.innerHTML;
    }
}

registry.category("public.interactions").add("user_websites.headline_editor", HeadlineEditor);
