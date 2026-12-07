/** @odoo-module **/

// The headline editor keeps the plain field and the hidden markup field in step with the editable box.
import { describe, expect, test } from "@odoo/hoot";
import { HeadlineEditor } from "@user_websites/js/headline_editor";

describe("headline_editor", () => {
    describe.current.tags("user_websites_rich_editor");

    test("sync copies the text to the plain field and the markup to the hidden field", () => {
        // Tests [@ANCHOR: user_websites_js_headline_editor]
        // Tests [@ANCHOR: user_websites:headline_editor_sync]
        // Tests [@ANCHOR: user_websites:headline_editor_start]
        const editor = Object.create(HeadlineEditor.prototype);
        editor.area = document.createElement("div");
        editor.area.innerHTML = "Hello  <strong>big</strong> <em>world</em>";
        editor.plain = document.createElement("input");
        editor.html = document.createElement("input");
        editor.sync();
        expect(editor.plain.value).toBe("Hello big world");
        expect(editor.html.value).toBe("Hello  <strong>big</strong> <em>world</em>");
    });
});
