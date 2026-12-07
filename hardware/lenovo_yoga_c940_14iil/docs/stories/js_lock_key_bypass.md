# `gnome-shell/yoga-lock-key-bypass@hams.com/{bypass,extension}.js`

Keeps Caps, Shift, Num and Scroll Lock key events away from IBus on the Yoga C940, so a lost IBus reply cannot leave
Wayland clients with a Caps Lock state that differs from the LED (the 2026-12-04 inverted-capitals-after-resume bug; cause
analysis in `README.md`). Tests: `tests/test_lock_key_bypass.py`.

## `install()` [@ANCHOR: lenovo_yoga_c940_14iil:js_lockbypass_install]

`install(proto)` takes `IBus.InputContext.prototype` and returns a function that undoes it. It replaces
`process_key_event_async` so that, when called with a callback and a lock keyval (`LOCK_KEYVALS`: Caps_Lock 0xffe5,
Shift_Lock 0xffe6, Num_Lock 0xff7f, Scroll_Lock 0xff14), it does not ask IBus: an idle callback hands the callback a marker
result, and the replaced `process_key_event_async_finish` turns that marker into `false` ("not handled"), so gnome-shell
puts the key event back at once. All other calls, including the promise style (no callback) used for virtual keys, go to the
original. Pure of side effects beyond the two prototype properties. Test: `test_lock_keys_answered_at_once_other_keys_pass_through`.

## `YogaLockKeyBypass` [@ANCHOR: lenovo_yoga_c940_14iil:js_lockbypass_extension_class]

The default export, a GNOME Shell extension (GNOME 45+ module style; `metadata.json` lists shell version 48). It holds one
private field, `_undo`. No transmitter, network or file access. Test: `test_extension_class_enable_disable_are_wired`.

## `enable()` [@ANCHOR: lenovo_yoga_c940_14iil:js_lockbypass_enable]

Called by the shell at login or when the user switches the extension on: stores the result of `install()` on the IBus input
context prototype in `_undo`. Call `disable()` before enabling again.

## `disable()` [@ANCHOR: lenovo_yoga_c940_14iil:js_lockbypass_disable]

Calls `_undo` if set, restoring the original IBus methods, and clears it. Safe to call when `enable()` never ran.
