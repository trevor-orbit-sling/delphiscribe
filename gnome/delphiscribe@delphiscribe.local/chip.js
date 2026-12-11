import Clutter from 'gi://Clutter';
import GLib from 'gi://GLib';
import Pango from 'gi://Pango';
import Shell from 'gi://Shell';
import St from 'gi://St';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';

import {
    CHIP_MS, ERROR_CHIP_MS, PREVIEW_TIMEOUT_MS, chipPlacement, clip, escapeMarkup, previewAction,
} from './editing.js';

const TONES = {
    ok: 'background-color: rgba(16, 35, 45, 0.94); color: #f2f4ee; border: 1px solid rgba(128, 222, 207, 0.55);',
    edit: 'background-color: rgba(43, 30, 8, 0.95); color: #ffe7b8; border: 1px solid rgba(244, 185, 66, 0.85);',
    error: 'background-color: #10232d; color: #f2f4ee; border: 1px solid #c78272; box-shadow: 0 0 6px 1px rgba(187, 102, 84, 0.24);',
};
const CHIP_STYLE = 'border-radius: 14px; padding: 6px 14px; font-size: 12.5px; font-weight: 600;';
const PANEL_STYLE = 'background-color: rgba(16, 35, 45, 0.97); color: #f2f4ee; border-radius: 14px; ' +
    'border: 1px solid rgba(244, 185, 66, 0.7); padding: 14px 16px; spacing: 8px;';
const BUTTON_STYLE = 'border-radius: 8px; padding: 5px 12px; font-size: 12.5px; ' +
    'background-color: rgba(255, 255, 255, 0.08); color: #f2f4ee;';
const PRIMARY_STYLE = 'border-radius: 8px; padding: 5px 12px; font-size: 12.5px; font-weight: 600; ' +
    'background-color: #f4b942; color: #2b1e08;';

const KEY_NAMES = new Map([
    [Clutter.KEY_Return, 'Return'],
    [Clutter.KEY_KP_Enter, 'KP_Enter'],
    [Clutter.KEY_Escape, 'Escape'],
    [Clutter.KEY_c, 'c'],
    [Clutter.KEY_C, 'C'],
]);

function animations() {
    return St.Settings.get().enable_animations;
}

function caretRect() {
    // GNOME keeps the caret rectangle the focused app reported to the input
    // method. It is private, so treat anything unexpected as unknown.
    const rect = Main.inputMethod?.currentFocus ? Main.inputMethod._cursorRect : null;
    return rect && Number.isFinite(rect.x) && Number.isFinite(rect.y) ? rect : null;
}

function monitorFor(window) {
    const index = window.get_monitor();
    return index < 0 ? null : global.display.get_monitor_geometry(index);
}

/** Window feedback. Only recovery messages offer interactive controls. */
export class Chip {
    constructor({recovery = false} = {}) {
        this._box = new St.BoxLayout({
            name: 'delphiscribe-chip', visible: false, style: CHIP_STYLE + TONES.ok,
        });
        this._label = new St.Label({x_expand: true, y_align: Clutter.ActorAlign.CENTER});
        this._label.clutter_text.set_single_line_mode(false);
        this._label.clutter_text.line_wrap = true;
        this._label.clutter_text.line_wrap_mode = Pango.WrapMode.WORD_CHAR;
        this._label.clutter_text.ellipsize = Pango.EllipsizeMode.NONE;
        this._box.add_child(this._label);
        if (recovery) {
            this._copy = new St.Button({label: 'Copy', style_class: 'button', can_focus: true});
            this._close = new St.Button({
                label: '×', accessible_name: 'Dismiss', style_class: 'button', can_focus: true,
            });
            for (const control of [this._copy, this._close]) {
                control.style = 'padding: 4px 9px; margin-left: 6px;';
                this._box.add_child(control);
            }
            this._copy.connect('clicked', () => {
                if (this._onCopy?.()) {
                    this.show(this._window, '✓ Copied', {nearCaret: false});
                } else {
                    this._label.text = 'Couldn’t copy. Try again.';
                    this._layout();
                }
            });
            this._close.connect('clicked', () => this.hide());
            Main.ctrlAltTabManager.addGroup(this._box, 'DelphiScribe', 'edit-copy-symbolic',
                {proxy: this._copy});
        }
        Main.layoutManager.addChrome(this._box, {trackFullscreen: false});
        this._timer = 0;
        this._window = null;
        this._windowSignals = [];
    }

    /**
     * Show `text` for `window`. `tone` is ok, edit or error. A chip with
     * `persistent` stays until replaced or hidden; others fade on their own.
     */
    show(window, text, {tone = 'ok', persistent = false, nearCaret = true, onCopy = null, onUnavailable = null} = {}) {
        if (!window || !text)
            return;
        this._clearTimer();
        this._watch(window);
        this._onCopy = onCopy;
        this._onUnavailable = onUnavailable;
        if (this._copy)
            this._copy.visible = this._close.visible = Boolean(onCopy);
        this._box.remove_all_transitions();
        this._box.style = CHIP_STYLE + (TONES[tone] ?? TONES.ok);
        if (onCopy)
            this._label.clutter_text.set_markup(`${escapeMarkup(text)}\n<small>Your text is ready to copy.</small>`);
        else
            this._label.text = text;
        this._nearCaret = nearCaret;
        this._box.opacity = 255;
        this._box.show();
        this._layout();
        if (!persistent) {
            const duration = tone === 'error' ? ERROR_CHIP_MS : CHIP_MS;
            this._timer = GLib.timeout_add(GLib.PRIORITY_DEFAULT, duration, () => {
                this._timer = 0;
                this._fade();
                return GLib.SOURCE_REMOVE;
            });
        }
    }

    unavailable() {
        const fallback = this._onUnavailable;
        this.hide();
        fallback?.();
    }

    hide() {
        this._onCopy = null;
        this._onUnavailable = null;
        this._clearTimer();
        this._box.remove_all_transitions();
        this._box.hide();
        this._unwatch();
    }

    destroy() {
        this.hide();
        this._box.destroy();
    }

    _fade() {
        if (!animations()) {
            this.hide();
            return;
        }
        this._box.ease({
            opacity: 0,
            duration: 400,
            mode: Clutter.AnimationMode.EASE_OUT_QUAD,
            onComplete: () => this.hide(),
        });
    }

    _clearTimer() {
        if (this._timer) {
            GLib.Source.remove(this._timer);
            this._timer = 0;
        }
    }

    _watch(window) {
        if (window === this._window)
            return;
        this._unwatch();
        this._window = window;
        this._windowSignals = [
            window.connect('position-changed', () => this._layout()),
            window.connect('size-changed', () => this._layout()),
            window.connect('unmanaged', () => this.unavailable()),
        ];
    }

    _unwatch() {
        for (const signal of this._windowSignals)
            this._window.disconnect(signal);
        this._windowSignals = [];
        this._window = null;
    }

    _layout() {
        if (!this._window)
            return;
        const frame = this._window.get_frame_rect();
        this._box.set_size(-1, -1);
        const [, naturalWidth] = this._box.get_preferred_width(-1);
        const width = Math.min(naturalWidth, 440, Math.max(160, frame.width - 40));
        const [, height] = this._box.get_preferred_height(width);
        this._box.set_size(width, height);
        const {x, y} = chipPlacement({
            frame, caret: this._nearCaret ? caretRect() : null, size: {width, height},
            monitor: monitorFor(this._window),
        });
        this._box.set_position(x, y);
    }
}

function grabHoldsKeyboard(grab) {
    if (typeof grab.is_revoked === 'function' && grab.is_revoked())
        return false;
    if (typeof grab.get_seat_state === 'function' && Clutter.GrabState)
        return grab.get_seat_state() === Clutter.GrabState.ALL;
    return true;
}

function button(label, primary, onClick) {
    const widget = new St.Button({
        label, style: primary ? PRIMARY_STYLE : BUTTON_STYLE, can_focus: false, reactive: true,
    });
    widget.connect('clicked', onClick);
    return widget;
}

/**
 * The rewrite preview: the old text struck through, the new text, and
 * Replace, Try again, Copy and Cancel. While open it holds a modal grab so
 * no key reaches the app. Every way of closing it releases the grab.
 */
export class Preview {
    constructor({window, original, rewritten, editKey, onAction}) {
        this._window = window;
        this._onAction = onAction;
        this._pressed = null;
        this._grab = null;
        this._closed = false;

        // A full-screen layer catches clicks outside the panel, which cancel.
        this._layer = new St.Widget({reactive: true, can_focus: true, layout_manager: new Clutter.FixedLayout()});
        this._panel = new St.BoxLayout({orientation: Clutter.Orientation.VERTICAL, reactive: true, style: PANEL_STYLE});
        this._title = new St.Label({text: 'Replace with this?', style: 'font-weight: 600; font-size: 12.5px; color: #f4b942;'});
        this._panel.add_child(this._title);

        const old = new St.Label({style: 'font-size: 13px; color: #b2c7cb;'});
        old.clutter_text.line_wrap = true;
        old.clutter_text.line_wrap_mode = Pango.WrapMode.WORD_CHAR;
        old.clutter_text.set_markup(`<s>${escapeMarkup(clip(original))}</s>`);
        this._panel.add_child(old);

        const next = new St.Label({text: clip(rewritten), style: 'font-size: 14px; color: #f2f4ee;'});
        next.clutter_text.line_wrap = true;
        next.clutter_text.line_wrap_mode = Pango.WrapMode.WORD_CHAR;
        this._panel.add_child(next);

        this._status = new St.Label({style: 'font-size: 12px; color: #ffd9cf;', visible: false});
        this._status.clutter_text.line_wrap = true;
        this._panel.add_child(this._status);

        const actions = new St.BoxLayout({style: 'spacing: 8px; padding-top: 4px;'});
        this._replace = button('Replace  ⏎', true, () => this._act('replace'));
        actions.add_child(this._replace);
        if (editKey)
            actions.add_child(button(`Try again  ${editKey}`, false, () => this._act('retry')));
        this._copy = button('Copy', false, () => this._act('copy'));
        actions.add_child(this._copy);
        actions.add_child(button('Cancel  Esc', false, () => this._act('cancel')));
        this._panel.add_child(actions);

        this._layer.add_child(this._panel);
        this._layer.connect('button-press-event', (_actor, event) => {
            if (event.get_source() === this._layer)
                this._act('cancel');
            return Clutter.EVENT_STOP;
        });
        this._layer.connect('key-press-event', (_actor, event) => this._key(event, true));
        this._layer.connect('key-release-event', (_actor, event) => this._key(event, false));
        Main.uiGroup.add_child(this._layer);
        this._layer.set_position(0, 0);
        this._layer.set_size(global.stage.width, global.stage.height);
        this._layout();
        this._unmanaged = window.connect('unmanaged', () => this._act('cancel'));
        this._timeout = GLib.timeout_add(GLib.PRIORITY_DEFAULT, PREVIEW_TIMEOUT_MS, () => {
            this._timeout = 0;
            this._act('cancel');
            return GLib.SOURCE_REMOVE;
        });
    }

    /** Take the keyboard. Returns false when GNOME refuses, and the preview should close. */
    open() {
        try {
            this._grab = Main.pushModal(this._layer, {actionMode: Shell.ActionMode.POPUP});
        } catch (error) {
            console.error(error);
            this._grab = null;
        }
        if (!this._grab)
            return false;
        // Keys must not reach the app while the preview is open. Older GNOME
        // can grant a grab without the keyboard; GNOME 51 grabs are whole but
        // can be revoked. Either way, close at once.
        if (!grabHoldsKeyboard(this._grab)) {
            this.close();
            return false;
        }
        this._layer.grab_key_focus();
        return true;
    }

    /** Explain why Replace is not possible and leave Copy and Cancel. */
    replaceUnavailable(message) {
        this._title.text = 'Couldn’t replace safely';
        this._status.text = message;
        this._status.show();
        this._replace.hide();
        this._copyOnly = true;
        this._layout();
    }

    close() {
        if (this._closed)
            return;
        this._closed = true;
        if (this._grab) {
            Main.popModal(this._grab);
            this._grab = null;
        }
        if (this._timeout) {
            GLib.Source.remove(this._timeout);
            this._timeout = 0;
        }
        this._window.disconnect(this._unmanaged);
        this._layer.destroy();
    }

    get closed() {
        return this._closed;
    }

    _act(action) {
        if (this._closed)
            return;
        if (action === 'replace' && this._copyOnly)
            action = 'copy';
        if (action)
            this._onAction(action);
    }

    _key(event, pressed) {
        const symbol = event.get_key_symbol();
        const state = event.get_state();
        const name = KEY_NAMES.get(symbol) ?? '';
        const action = previewAction(name, {
            control: Boolean(state & Clutter.ModifierType.CONTROL_MASK),
            alt: Boolean(state & Clutter.ModifierType.MOD1_MASK),
            superKey: Boolean(state & (Clutter.ModifierType.SUPER_MASK | Clutter.ModifierType.MOD4_MASK)),
        });
        // Act on release of a key that was pressed while the preview was open,
        // so a key held from before cannot trigger anything, and so no release
        // reaches the app after the grab ends.
        if (pressed)
            this._pressed = action;
        else if (action && this._pressed === action) {
            this._pressed = null;
            this._act(action);
        }
        return Clutter.EVENT_STOP;
    }

    _layout() {
        const frame = this._window.get_frame_rect();
        const monitor = monitorFor(this._window) ?? frame;
        const width = Math.min(560, Math.max(320, frame.width - 48), monitor.width - 32);
        this._panel.set_width(width);
        const [, height] = this._panel.get_preferred_height(width);
        const x = Math.max(monitor.x + 16, Math.min(frame.x + (frame.width - width) / 2,
            monitor.x + monitor.width - width - 16));
        const y = Math.max(monitor.y + 16, Math.min(frame.y + frame.height - height - 40,
            monitor.y + monitor.height - height - 16));
        this._panel.set_position(Math.round(x), Math.round(y));
    }
}

/** Put text on the clipboard. */
export function copyText(text) {
    St.Clipboard.get_default().set_text(St.ClipboardType.CLIPBOARD, text);
}
