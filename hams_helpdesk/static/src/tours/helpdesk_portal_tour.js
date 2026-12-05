// Copyright © Bruce Perens K6BP.
// SPDX-License-Identifier: AGPL-3.0-or-later
// [@ANCHOR: COMM_helpdesk_portal_tour]
/** @odoo-module **/
import { registry } from "@web/core/registry";
import { TourUtils } from "@zero_sudo/js/tour_utils";

registry.category("web_tour.tours").add("helpdesk_portal_tour", {
    url: "/my/tickets?debug=1",
    steps: () => [
        // Each page load can auto-show the cookies bar, a .modal that makes web_tour refuse clicks elsewhere.
        TourUtils.dismissCookiesBar(),
        {
            // Tests [@ANCHOR: COMM_helpdesk_portal_list]
            content: "Click on New Ticket",
            trigger: '.o_tour_new_ticket',
            run: 'click',
            expectUnloadPage: true,
        },
        TourUtils.dismissCookiesBar(),
        {
            // Tests [@ANCHOR: COMM_helpdesk_portal_new]
            content: "Fill Subject",
            trigger: 'input[name="name"]',
            run: 'edit Tour Ticket',
        },
        {
            content: "Fill Callsign",
            trigger: 'input[name="callsign"]',
            run: 'edit K1AAA',
        },
        {
            content: "Fill Description",
            trigger: 'textarea[name="description"]',
            run: 'edit This is a ticket created by a tour.',
        },
        {
            content: "Submit Ticket",
            trigger: '.o_tour_submit_ticket',
            run: 'click',
            expectUnloadPage: true,
        },
        TourUtils.dismissCookiesBar(),
        {
            // Tests [@ANCHOR: COMM_helpdesk_portal_detail]
            content: "Wait for Detail Page",
            trigger: '.breadcrumb-item.active',
            run: function() {},
        },
        {
            content: "Verify Callsign",
            trigger: '.o_helpdesk_callsign',
            run: function() {
                const callsignEl = document.querySelector('.o_helpdesk_callsign');
                if (callsignEl && callsignEl.textContent.trim() === 'K1AAA') {
                    return;
                }
                throw new Error("Callsign K1AAA not found in detail page");
            },
        },
        {
            content: "Close Ticket",
            trigger: '.o_tour_close_ticket',
            run: 'click',
            expectUnloadPage: true,
        },
        {
            content: "Verify Closed Status",
            trigger: '.o_helpdesk_status_badge',
            run: function() {}
        }
    ]
});
