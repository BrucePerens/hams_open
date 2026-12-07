# Upstream drafts (not shipped in any .deb)

`gnome-shell-48.7-inputmethod-never-drop-key-events.patch` (applies with `patch -p1` to gnome-shell 48.7, Debian 13 `48.7-0+deb13u2`):
in GNOME Shell's js/misc/inputMethod.js, `vfunc_filter_key_event` hands every key event of a focused text field to IBus and mutter does not show
the event to the Wayland keyboard state until the shell calls `notify_key_event`. When the IBus reply comes from a stale context,
or fails, the event was dropped for good. For Caps Lock that makes the clients' Lock state differ from the LED for the rest of the
session (the 2026-12-04 yoga1 bug, see ../README.md). The patch notifies the event back unhandled on those two paths.

Not built or run (no gnome-shell build here), not reported to GNOME: filing upstream needs Bruce's authorization. The package
ships the extension workaround instead, so it does not conflict with Debian's gnome-shell.

A mutter-side alternative is for `meta_wayland_keyboard_update` to take the locked modifiers from the event's raw key state
(`clutter_event_get_key_state`) when they differ from its own xkb state, so the two states re-converge on any later key press;
not written, as that is a behaviour change in mutter's input path that needs its test suite.
