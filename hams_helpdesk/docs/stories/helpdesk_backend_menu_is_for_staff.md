# Story: The Helpdesk App Is Shown Only to Helpdesk Staff

As an **internal user who is not on the helpdesk team**, I do not want a Helpdesk app in my menu whose every
screen answers "access denied", so that I only see the apps I can use.

`[@ANCHOR: hams_helpdesk:helpdesk_menu_groups]` **Interface:** the top menu `menu_hams_helpdesk_root`
(`views/helpdesk_ticket_views.xml`) carries `group_helpdesk_user`, and every child menu (Tickets, Spam / Phishing
Review, My Shift, Audit & Reporting, Server Exceptions) inherits it, so an internal user without the group
does not see the app. The managers' Audit & Reporting entry still needs `group_helpdesk_manager`. The model
access rights are what actually protect the tickets; the menu group only stops the dead menu. Tested by
`test_hams_helpdesk_backend_menu_is_for_helpdesk_staff`.
