/** @odoo-module **/
/**
 * Copyright © Bruce Perens K6BP.
 * SPDX-License-Identifier: AGPL-3.0-or-later
 **/
// Hover / focus / tap definitions for the glossary words of a page (knowledge/glossary_linker.py marks them up).
//
// A glossary word is `.glossary-term` with `aria-describedby` naming a hidden `.glossary-def` that holds the definition (so a
// screen reader reads the definition with no script), and, when it is the first mention, an <a href=".../glossary#term-x">.
// This file shows the definition in one bubble (role=tooltip) appended to the page's <main> (to <body> when there is none):
//   * mouse: on pointer over, kept while the pointer is over the bubble (WCAG 1.4.13), closed shortly after it leaves;
//   * keyboard: on focus, closed on blur; Escape closes it (WCAG 1.4.13 dismissable);
//   * touch: a tap opens it (a tap on a link shows the definition first; a second tap on the same word follows the link, and the
//     bubble has an "Open glossary entry" link), a tap elsewhere closes it.
// The bubble is placed under the word (above it when there is no room) and kept inside the viewport.
// No Odoo import: hoot and the static browser test load this very file.

const GAP = 8;
const MARGIN = 8;
const HIDE_DELAY_MS = 200;

/** The definition text of a glossary word, from the element its aria-describedby names ("" when there is none). */
// [@ANCHOR: knowledge:glossary_tooltip_definition_of]
export function definitionOf(term) {
    const id = (term.getAttribute("aria-describedby") || "").split(/\s+/)[0];
    const def = id ? term.ownerDocument.getElementById(id) : null;
    return def ? def.textContent.trim() : "";
}

/** Where to put a bubble of `size` for a word at `rect` in a viewport `view`: under the word, above it when there is no room
 * below (and more above), clamped so it is inside the viewport with a margin. Pure, for the tests. */
// [@ANCHOR: knowledge:glossary_tooltip_place_bubble]
export function placeBubble(rect, size, view) {
    let left = rect.left + rect.width / 2 - size.width / 2;
    left = Math.max(MARGIN, Math.min(left, view.width - size.width - MARGIN));
    let top = rect.bottom + GAP;
    const fitsBelow = top + size.height + MARGIN <= view.height;
    const aboveTop = rect.top - GAP - size.height;
    if (!fitsBelow && aboveTop >= MARGIN) {
        top = aboveTop;
    } else if (!fitsBelow) {
        top = Math.max(MARGIN, view.height - size.height - MARGIN);
    }
    return { left, top };
}

/**
 * Wires the glossary words under `root`. Returns {show, hide, destroy, bubble} (show/hide for the tests).
 * Delegated: words added later (a new lesson rendered into root) work without wiring again.
 */
// [@ANCHOR: knowledge:glossary_tooltip_hover_focus_tap]
export function installGlossaryTooltips(root, options = {}) {
    const doc = root.ownerDocument;
    const win = doc.defaultView;
    const hideDelay = options.hideDelay === undefined ? HIDE_DELAY_MS : options.hideDelay;
    let bubble = null;
    let text = null;
    let more = null;
    let current = null; // the word whose bubble is showing
    let hideTimer = null;
    let lastPointerType = "mouse";
    let tappedShownTerm = false; // the pointerdown that began this click was a touch on the word whose bubble was already open

    function ensureBubble() {
        if (bubble) {
            return bubble;
        }
        bubble = doc.createElement("div");
        bubble.className = "glossary-tooltip";
        bubble.id = "glossary-tooltip";
        bubble.setAttribute("role", "tooltip");
        bubble.hidden = true;
        text = doc.createElement("span");
        text.className = "glossary-tooltip-text";
        more = doc.createElement("a");
        more.className = "glossary-tooltip-more";
        more.textContent = "Open glossary entry";
        more.hidden = true;
        bubble.append(text, more);
        bubble.addEventListener("pointerenter", cancelHide);
        bubble.addEventListener("pointerleave", scheduleHide);
        // Inside the page's main landmark when there is one (a bubble outside every landmark fails axe's "region" rule), else <body>.
        (root.closest("main, [role=main]") || doc.body).appendChild(bubble);
        return bubble;
    }

    function termOf(node) {
        const term = node && node.closest ? node.closest(".glossary-term[aria-describedby]") : null;
        return term && root.contains(term) && definitionOf(term) ? term : null;
    }

    function cancelHide() {
        if (hideTimer) {
            win.clearTimeout(hideTimer);
            hideTimer = null;
        }
    }

    function scheduleHide() {
        cancelHide();
        hideTimer = win.setTimeout(hide, hideDelay);
    }

    function show(term) {
        cancelHide();
        const box = ensureBubble();
        text.textContent = definitionOf(term);
        const href = term.tagName === "A" ? term.getAttribute("href") : "";
        more.hidden = !href;
        if (href) {
            more.setAttribute("href", href);
        }
        if (current && current !== term) {
            current.removeAttribute("aria-expanded");
        }
        current = term;
        box.hidden = false;
        place(term);
    }

    /** Puts the open bubble under (or above) its word, inside the viewport; used when it opens and when the page moves. */
    function place(term) {
        const box = bubble;
        box.style.visibility = "hidden";
        box.style.left = "0px";
        box.style.top = "0px";
        const size = box.getBoundingClientRect();
        const view = { width: doc.documentElement.clientWidth || win.innerWidth, height: win.innerHeight };
        const rect = term.getBoundingClientRect();
        if (rect.bottom < 0 || rect.top > view.height || rect.right < 0 || rect.left > view.width) {
            hide(); // the word has been scrolled out of sight
            return;
        }
        const spot = placeBubble(rect, size, view);
        box.style.left = Math.round(spot.left) + "px";
        box.style.top = Math.round(spot.top) + "px";
        box.style.visibility = "visible";
    }

    function hide() {
        cancelHide();
        if (bubble) {
            bubble.hidden = true;
        }
        current = null;
    }

    const onPointerDown = (ev) => {
        lastPointerType = ev.pointerType || "mouse";
        // Before the tap moves the focus (which opens the bubble), so this says whether the bubble was open already.
        tappedShownTerm = lastPointerType === "touch" && Boolean(current) && current === termOf(ev.target);
        if (current && !termOf(ev.target) && !(bubble && bubble.contains(ev.target))) {
            hide();
        }
    };
    const onPointerOver = (ev) => {
        if (ev.pointerType === "touch") {
            return;
        }
        const term = termOf(ev.target);
        if (term && term !== current) {
            show(term);
        } else if (term) {
            cancelHide();
        }
    };
    const onPointerOut = (ev) => {
        if (ev.pointerType === "touch" || !termOf(ev.target)) {
            return;
        }
        if (!ev.relatedTarget || !(bubble && bubble.contains(ev.relatedTarget)) && termOf(ev.relatedTarget) !== current) {
            scheduleHide();
        }
    };
    const onFocusIn = (ev) => {
        const term = termOf(ev.target);
        if (term) {
            show(term);
        }
    };
    const onFocusOut = (ev) => {
        if (termOf(ev.target) && !(bubble && ev.relatedTarget && bubble.contains(ev.relatedTarget))) {
            hide();
        }
    };
    const onKeyDown = (ev) => {
        if (ev.key === "Escape" && current) {
            hide();
        } else if ((ev.key === "Enter" || ev.key === " ") && ev.target && ev.target.classList
                   && ev.target.classList.contains("glossary-term") && ev.target.tagName !== "A") {
            ev.preventDefault();
            const term = termOf(ev.target);
            if (term) {
                current === term ? hide() : show(term);
            }
        }
    };
    const onClick = (ev) => {
        const term = termOf(ev.target);
        if (!term || lastPointerType !== "touch") {
            return;
        }
        // Touch has no hover: the first tap shows the definition (and does not follow the link), the second tap on the same word
        // follows it; the bubble carries a link of its own.
        if (!tappedShownTerm) {
            ev.preventDefault();
            show(term);
        } else if (term.tagName !== "A") {
            hide();
        }
    };
    // The browser scrolls a focused word into view after the focus event, so a scroll or resize moves the bubble with its word
    // instead of closing it (it closes only when the word is out of sight).
    const reposition = () => {
        if (current) {
            place(current);
        }
    };
    const onMutation = () => {
        if (current && !root.contains(current)) {
            hide();
        }
    };

    root.addEventListener("pointerover", onPointerOver);
    root.addEventListener("pointerout", onPointerOut);
    root.addEventListener("focusin", onFocusIn);
    root.addEventListener("focusout", onFocusOut);
    root.addEventListener("click", onClick);
    doc.addEventListener("pointerdown", onPointerDown, true);
    doc.addEventListener("keydown", onKeyDown, true);
    win.addEventListener("scroll", reposition, true);
    win.addEventListener("resize", reposition);
    const observer = new win.MutationObserver(onMutation);
    observer.observe(root, { childList: true, subtree: true });

    return {
        show,
        hide,
        get bubble() {
            return bubble;
        },
        destroy() {
            hide();
            observer.disconnect();
            root.removeEventListener("pointerover", onPointerOver);
            root.removeEventListener("pointerout", onPointerOut);
            root.removeEventListener("focusin", onFocusIn);
            root.removeEventListener("focusout", onFocusOut);
            root.removeEventListener("click", onClick);
            doc.removeEventListener("pointerdown", onPointerDown, true);
            doc.removeEventListener("keydown", onKeyDown, true);
            win.removeEventListener("scroll", reposition, true);
            win.removeEventListener("resize", reposition);
            if (bubble) {
                bubble.remove();
                bubble = null;
            }
        },
    };
}

/**
 * Starts the definitions on a page's <main> when the page has glossary words (knowledge/glossary_linker.py marks them up); null when it has none.
 * Words added to the page later are not seen: the lesson player installs its own on its own root.
 */
// [@ANCHOR: knowledge:glossary_tooltip_start_on_page]
export function startOnPage(main) {
    return main && main.querySelector(".glossary-term[aria-describedby]") ? installGlossaryTooltips(main) : null;
}
