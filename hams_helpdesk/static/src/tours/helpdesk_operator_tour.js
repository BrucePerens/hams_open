// Copyright © Bruce Perens K6BP.
// SPDX-License-Identifier: AGPL-3.0-or-later
// [@ANCHOR: COMM_helpdesk_operator_tour]
/** @odoo-module **/
import { registry } from "@web/core/registry";
import { TourUtils } from "@zero_sudo/js/tour_utils";

registry.category("web_tour.tours").add("helpdesk_operator_tour", {
    url: "/odoo?debug=1&action=hams_helpdesk.action_hams_helpdesk_ticket",
    steps: () => [
        {
            // Tests [@ANCHOR: COMM_helpdesk_ticket_list]
            content: "Click Create Ticket",
            trigger: '.o_list_button_add',
            run: 'click',
        },
        {
            // Tests [@ANCHOR: COMM_helpdesk_ticket_form]
            content: "Fill Subject",
            trigger: 'div[name="name"] input',
            run: 'edit Operator Tour Ticket',
        },
        {
            content: "Click away to blur",
            trigger: '.o_form_sheet',
            run: 'click',
        },
    ].concat(TourUtils.safeSave()).concat([
        {
            content: "Click Shift Handoff",
            trigger: 'button[name="action_shift_handoff"]',
            run: 'click',
        },
        {
            content: "Wait for Wizard",
            trigger: '.modal-body',
            run: function() {},
        },
        {
            content: "Select New User",
            trigger: 'div[name="new_user_id"] input',
            run: 'edit Helpdesk Manager',
        },
        {
            content: "Wait for debounce",
            trigger: 'div[name="new_user_id"] input',
            run: function() {}
        },
        {
            // Only a row of the finished search marks the typed name. The "Loading..." row carries the item class too and a click
            // on it picks nothing, and the list from before the search can start with somebody else.
            content: "Pick the searched user",
            trigger: '.o-autocomplete--dropdown-item:not(.o_m2o_dropdown_option) .text-primary.fw-bold',
            run: 'click',
        },
        {
            content: "Wait for the picked user to be set",
            trigger: 'div[name="new_user_id"] input:value("Helpdesk Manager")',
        },
        // The input takes the picked value one render before the dropdown is removed, so both are waited for.
        TourUtils.waitForAbsence('.o-autocomplete--dropdown-item', 'Wait for the dropdown to close'),
        {
            content: "Fill Notes",
            trigger: 'div[name="handoff_notes"] textarea',
            run: 'edit Handing off for the night.',
        },
        {
            content: "Force Blur for Notes",
            trigger: '.modal-body',
            run: 'click',
        },
        {
            content: "Wait for OWL state sync",
            trigger: '.modal-body',
            run: function() {}
        },
        {
            content: "Confirm Handoff",
            trigger: 'button[name="action_confirm_handoff"]',
            run: 'click',
        },
        TourUtils.waitForAbsence('.modal', 'Wait for modal to close'),
        {
            content: "Wait for form to reload",
            trigger: '.o_form_sheet', // wait for form sheet to render first
            run: function() {}
        },
        {
            content: "Final click to finish tour",
            trigger: '.o_form_sheet',
            run: 'click'
        }
    ])
});
