/** @odoo-module **/
/* Copyright © Bruce Perens K6BP. SPDX-License-Identifier: AGPL-3.0-or-later */

// The definition bubble of a page's glossary words (static/src/js/glossary_tooltip.js): shown on hover and on focus with the text
// of the word's hidden definition, closed by Escape, kept inside the viewport, a first tap on a link shows the definition instead of
// following it. Events are dispatched by hand (pointer type included) so the test does not depend on hoot's own pointer model.
import { describe, expect, test, getFixture } from "@odoo/hoot";
import { definitionOf, installGlossaryTooltips, placeBubble, startOnPage } from "@knowledge/js/glossary_tooltip";

const LESSON = `
    <p><a class="glossary-term glossary-link" href="/training/glossary#term-ohm" aria-describedby="glossary-def-1">ohms</a>
    <span class="glossary-def" id="glossary-def-1" hidden>The unit of resistance.</span>
    and <span class="glossary-term" tabindex="0" aria-describedby="glossary-def-2">Ohm</span>
    <span class="glossary-def" id="glossary-def-2" hidden>The unit of resistance.</span>
    and <span class="glossary-term">unmarked word</span></p>`;

function setup(html = LESSON) {
    const root = document.createElement("div");
    root.innerHTML = html;
    getFixture().appendChild(root);
    const tips = installGlossaryTooltips(root, { hideDelay: 0 });
    return { root, tips, link: root.querySelector("a.glossary-term"), span: root.querySelector("span.glossary-term[tabindex]") };
}
const pointer = (el, type, pointerType = "mouse", extra = {}) =>
    el.dispatchEvent(new PointerEvent(type, { bubbles: true, cancelable: true, pointerType, ...extra }));
const wait = (ms = 30) => new Promise((resolve) => setTimeout(resolve, ms));
const visible = (tips) => Boolean(tips.bubble) && !tips.bubble.hidden;

describe("glossary tooltip", () => {
    describe.current.tags("knowledge_glossary_tooltip");

    // Tests [@ANCHOR: knowledge:glossary_tooltip_definition_of]
    test("definitionOf reads the hidden definition the word points at", () => {
        const { root, link, tips } = setup();
        expect(definitionOf(link)).toBe("The unit of resistance.");
        expect(definitionOf(root.querySelector(".glossary-term:not([aria-describedby])"))).toBe("");
        tips.destroy();
    });

    test("hovering a word shows its definition in a role=tooltip bubble and leaving closes it", async () => {
        const { link, tips } = setup();
        pointer(link, "pointerover");
        expect(visible(tips)).toBe(true);
        expect(tips.bubble.getAttribute("role")).toBe("tooltip");
        expect(tips.bubble.textContent).toInclude("The unit of resistance.");
        pointer(link, "pointerout", "mouse", { relatedTarget: document.body });
        await wait();
        expect(visible(tips)).toBe(false);
        tips.destroy();
    });

    test("the bubble sits inside the page's main landmark, not outside every landmark", () => {
        const main = document.createElement("main");
        const root = document.createElement("div");
        root.innerHTML = LESSON;
        main.appendChild(root);
        getFixture().appendChild(main);
        const tips = installGlossaryTooltips(root, { hideDelay: 0 });
        pointer(root.querySelector("a.glossary-term"), "pointerover");
        expect(tips.bubble.parentElement).toBe(main);
        tips.destroy();
    });

    test("the pointer can move onto the bubble without it closing", async () => {
        const { link, tips } = setup();
        pointer(link, "pointerover");
        pointer(link, "pointerout", "mouse", { relatedTarget: tips.bubble });
        await wait();
        expect(visible(tips)).toBe(true);
        tips.destroy();
    });

    test("keyboard focus shows the definition, blur and Escape close it", () => {
        const { span, tips } = setup();
        span.dispatchEvent(new FocusEvent("focusin", { bubbles: true }));
        expect(visible(tips)).toBe(true);
        document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
        expect(visible(tips)).toBe(false);
        span.dispatchEvent(new FocusEvent("focusin", { bubbles: true }));
        span.dispatchEvent(new FocusEvent("focusout", { bubbles: true }));
        expect(visible(tips)).toBe(false);
        tips.destroy();
    });

    test("a scroll moves the bubble with its word instead of closing it", () => {
        const { span, tips } = setup();
        span.dispatchEvent(new FocusEvent("focusin", { bubbles: true }));
        window.dispatchEvent(new Event("scroll"));
        expect(visible(tips)).toBe(true);
        tips.destroy();
    });

    test("a word with no definition shows nothing", () => {
        const { root, tips } = setup();
        pointer(root.querySelector(".glossary-term:not([aria-describedby])"), "pointerover");
        expect(visible(tips)).toBe(false);
        tips.destroy();
    });

    test("a first tap on a link shows the definition and does not follow it", () => {
        const { link, tips } = setup();
        pointer(link, "pointerdown", "touch");
        const first = new MouseEvent("click", { bubbles: true, cancelable: true });
        link.dispatchEvent(first);
        expect(first.defaultPrevented).toBe(true);
        expect(visible(tips)).toBe(true);
        expect(tips.bubble.querySelector("a.glossary-tooltip-more").getAttribute("href")).toBe("/training/glossary#term-ohm");
        // The second tap on the open link is left to the browser (hoot itself may stop navigation, so defaultPrevented says nothing
        // here; the headless browser check follows the link): the bubble is not toggled off by it.
        pointer(link, "pointerdown", "touch");
        link.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
        expect(visible(tips)).toBe(true);
        tips.destroy();
    });

    test("a tap on a plain word toggles its definition", () => {
        const { span, tips } = setup();
        pointer(span, "pointerdown", "touch");
        span.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
        expect(visible(tips)).toBe(true);
        pointer(span, "pointerdown", "touch");
        span.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
        expect(visible(tips)).toBe(false);
        tips.destroy();
    });

    test("a tap elsewhere closes the bubble", () => {
        const { root, link, tips } = setup();
        pointer(link, "pointerdown", "touch");
        link.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
        pointer(root, "pointerdown", "touch");
        expect(visible(tips)).toBe(false);
        tips.destroy();
    });

    // Tests [@ANCHOR: knowledge:glossary_tooltip_place_bubble]
    test("placeBubble keeps the bubble inside the viewport and flips above when there is no room below", () => {
        const view = { width: 400, height: 300 };
        const size = { width: 200, height: 80 };
        const nearLeft = placeBubble({ left: 0, right: 30, top: 50, bottom: 70, width: 30 }, size, view);
        expect(nearLeft.left).toBe(8);
        const nearRight = placeBubble({ left: 380, right: 400, top: 50, bottom: 70, width: 20 }, size, view);
        expect(nearRight.left).toBe(400 - 200 - 8);
        const nearBottom = placeBubble({ left: 100, right: 140, top: 270, bottom: 290, width: 40 }, size, view);
        expect(nearBottom.top).toBe(270 - 8 - 80);
        const below = placeBubble({ left: 100, right: 140, top: 50, bottom: 70, width: 40 }, size, view);
        expect(below.top).toBe(78);
    });

    test("the shown bubble lies inside the viewport", () => {
        const { span, tips } = setup();
        pointer(span, "pointerover");
        const box = tips.bubble.getBoundingClientRect();
        expect(box.left >= 0).toBe(true);
        expect(box.right <= window.innerWidth).toBe(true);
        expect(box.top >= 0).toBe(true);
        tips.destroy();
    });

    // Tests [@ANCHOR: knowledge:glossary_tooltip_start_on_page]
    // Tests [@ANCHOR: knowledge:glossary_page_start]
    // Tests [@ANCHOR: knowledge:glossary_page_destroy]
    test("a page with glossary words gets the bubble, a page without gets none", async () => {
        const withWords = document.createElement("main");
        withWords.innerHTML = LESSON;
        getFixture().appendChild(withWords);
        const tips = startOnPage(withWords);
        expect(Boolean(tips)).toBe(true);
        tips.show(withWords.querySelector("a.glossary-term"));
        expect(tips.bubble.hidden).toBe(false);
        tips.destroy();
        const without = document.createElement("main");
        without.innerHTML = "<p>No glossary words.</p>";
        getFixture().appendChild(without);
        expect(startOnPage(without)).toBe(null);
        expect(startOnPage(null)).toBe(null);
    });
});
