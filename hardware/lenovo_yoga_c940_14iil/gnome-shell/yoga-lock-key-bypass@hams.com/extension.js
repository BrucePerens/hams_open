// SPDX-License-Identifier: GPL-3.0-or-later
import IBus from 'gi://IBus';
import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';
import {install} from './bypass.js';

// [@ANCHOR: lenovo_yoga_c940_14iil:js_lockbypass_extension_class]
export default class YogaLockKeyBypass extends Extension {
    // [@ANCHOR: lenovo_yoga_c940_14iil:js_lockbypass_enable]
    enable() {
        this._undo = install(IBus.InputContext.prototype);
    }

    // [@ANCHOR: lenovo_yoga_c940_14iil:js_lockbypass_disable]
    disable() {
        this._undo?.();
        this._undo = null;
    }
}
