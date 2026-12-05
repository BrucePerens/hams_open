// SPDX-License-Identifier: GPL-3.0-or-later
// Lock keys never go to IBus.
//
// gnome-shell's InputMethod sends every key event for a focused text field to IBus (process_key_event_async) and
// mutter does not show that event to the Wayland keyboard state until IBus answers and the shell puts a copy back
// (inputMethod.js notify_key_event).  A reply that never comes, or an error, loses the event for good, while the
// kernel LED (mutter's separate backend state) has already toggled.  For Caps Lock that leaves the clients with Caps
// Lock on after the LED shows it off.  Answering these keys at once with "not handled" puts them back immediately.
import GLib from 'gi://GLib';

// Caps_Lock, Shift_Lock, Num_Lock, Scroll_Lock
export const LOCK_KEYVALS = new Set([0xffe5, 0xffe6, 0xff7f, 0xff14]);
const BYPASSED = {};

// [@ANCHOR: lenovo_yoga_c940_14iil:js_lockbypass_install]
// proto: IBus.InputContext.prototype.  Returns a function that undoes the change.
export function install(proto) {
    const orig = proto.process_key_event_async;
    const origFinish = proto.process_key_event_async_finish;

    proto.process_key_event_async = function (keyval, keycode, state, timeout, cancellable, callback) {
        if (callback && LOCK_KEYVALS.has(keyval)) {
            GLib.idle_add(GLib.PRIORITY_DEFAULT, () => {
                callback(this, BYPASSED);
                return GLib.SOURCE_REMOVE;
            });
            return undefined;
        }
        return orig.call(this, keyval, keycode, state, timeout, cancellable, callback);
    };
    proto.process_key_event_async_finish = function (res) {
        if (res === BYPASSED)
            return false;
        return origFinish.call(this, res);
    };

    return () => {
        proto.process_key_event_async = orig;
        proto.process_key_event_async_finish = origFinish;
    };
}
