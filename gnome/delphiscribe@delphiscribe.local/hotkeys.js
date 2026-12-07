// How DelphiScribe keys behave. This module has no GNOME imports so Node can test it.
//
// Every key supports two styles. A quick tap starts a recording that keeps
// going until the next tap. Holding the key past TAP_MAX_MS is push-to-talk:
// releasing it stops the recording.

/** A press shorter than this is a tap. */
export const TAP_MAX_MS = 300;

export function classifyPress(heldMs) {
    return heldMs < TAP_MAX_MS ? 'tap' : 'hold';
}

/**
 * Turns key presses and releases into recording actions.
 *
 * press() returns 'start', 'stop' or 'ignore'. release() returns 'latch' (a
 * tap: keep recording until the next press), 'stop' (a hold ended) or
 * 'ignore'. Times are in milliseconds. Call reset() whenever the recording
 * ends for another reason, such as Escape or an error, so a later release of
 * a key that is still down does nothing.
 */
export class KeyGesture {
    constructor() {
        this.reset();
    }

    reset() {
        this.state = 'idle';
        this.key = null;
        this.pressedAt = 0;
    }

    /** `toggleOnly` keys, such as a pedal, start and stop on presses alone. */
    press(key, now, {toggleOnly = false} = {}) {
        switch (this.state) {
        case 'idle':
            this.key = key;
            this.pressedAt = now;
            this.state = toggleOnly ? 'latched' : 'holding';
            return 'start';
        case 'latched':
            // Any DelphiScribe key stops a tapped recording. Its release is
            // then ignored so it does not start another one.
            this.key = key;
            this.state = toggleOnly ? 'idle' : 'stopping';
            return 'stop';
        default:
            return 'ignore';
        }
    }

    release(key, now) {
        if (key !== this.key)
            return 'ignore';
        switch (this.state) {
        case 'holding':
            if (classifyPress(now - this.pressedAt) === 'tap') {
                this.state = 'latched';
                return 'latch';
            }
            this.reset();
            return 'stop';
        case 'stopping':
            this.reset();
            return 'ignore';
        default:
            return 'ignore';
        }
    }
}

const KEY_NAMES = new Map([
    ['Scroll_Lock', 'Scroll Lock'],
    ['Page_Up', 'Page Up'],
    ['Page_Down', 'Page Down'],
    ['Return', 'Enter'],
    ['space', 'Space'],
    ['BackSpace', 'Backspace'],
]);
const MODIFIER_NAMES = new Map([
    ['primary', 'Ctrl'], ['control', 'Ctrl'], ['ctrl', 'Ctrl'], ['alt', 'Alt'],
    ['shift', 'Shift'], ['super', 'Super'],
]);

/** A readable name for a GTK accelerator, such as "Ctrl+Alt+E" or "Scroll Lock". */
export function keyLabel(accelerator) {
    let rest = accelerator?.trim() ?? '';
    const parts = [];
    for (let match = /^<([^>]+)>/.exec(rest); match; match = /^<([^>]+)>/.exec(rest)) {
        parts.push(MODIFIER_NAMES.get(match[1].toLowerCase()) ?? match[1]);
        rest = rest.slice(match[0].length);
    }
    if (!rest)
        return parts.join('+');
    const key = KEY_NAMES.get(rest) ?? (rest.length === 1 ? rest.toUpperCase() : rest);
    return [...parts, key].join('+');
}
