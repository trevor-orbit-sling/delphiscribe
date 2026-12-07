// Words, placement and key rules for voice editing and the insertion chip.
// This module has no GNOME imports so Node can test it.

/** How long the chip after an insertion stays before it fades. */
export const CHIP_MS = 4000;
/** How long an error chip stays. Errors need a little longer to read. */
export const ERROR_CHIP_MS = 6000;
/** The preview closes by itself after this long so the keyboard is never held. */
export const PREVIEW_TIMEOUT_MS = 120_000;
/** Longest text the preview shows for each version. Copy and Replace use all of it. */
export const PREVIEW_CHARS = 600;
/** Gap between the chip and the caret or the window's bottom edge. */
const GAP = 10;
const BOTTOM_INSET = 28;

export function editingLabel(kind, words) {
    if (kind === 'selection')
        return words === 1 ? 'Editing 1 selected word…' : `Editing ${words} selected words…`;
    return 'Editing your last dictation…';
}

export function insertedTip(editKey) {
    return editKey ? `✓ Inserted · Edit ${editKey} · Undo Ctrl+Z` : '✓ Inserted · Undo Ctrl+Z';
}

/**
 * How many Shift+Left presses select `text`. Editors move by grapheme, so an
 * emoji with a skin tone or a letter with a combining accent is one step.
 */
export function graphemeCount(text) {
    if (typeof Intl !== 'undefined' && Intl.Segmenter) {
        let count = 0;
        // eslint-disable-next-line no-unused-vars
        for (const _ of new Intl.Segmenter(undefined, {granularity: 'grapheme'}).segment(text))
            count++;
        return count;
    }
    return [...text].length;
}

/** Shorten text for display, keeping its start and end. */
export function clip(text, max = PREVIEW_CHARS) {
    const characters = [...text.trim()];
    if (characters.length <= max)
        return characters.join('');
    const head = Math.ceil(max * 0.7);
    const tail = max - head - 1;
    return `${characters.slice(0, head).join('').trimEnd()} … ${characters.slice(-tail).join('').trimStart()}`;
}

/** Escape text for Pango markup. */
export function escapeMarkup(text) {
    return text.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')
        .replace(/"/g, '&quot;').replace(/'/g, '&apos;');
}

function inside(rect, area) {
    return rect.width >= 0 && rect.height > 0 &&
        rect.x >= area.x && rect.y >= area.y &&
        rect.x + rect.width <= area.x + area.width && rect.y + rect.height <= area.y + area.height;
}

function clamp(value, low, high) {
    return Math.max(low, Math.min(value, Math.max(low, high)));
}

/**
 * Where to put a chip of `size` for a window `frame`. Below the caret when the
 * input method reports a caret inside the window, above it when there is no
 * room below, otherwise at the bottom centre of the window. Always kept on the
 * window's monitor.
 */
export function chipPlacement({frame, caret, size, monitor}) {
    const area = monitor ?? frame;
    let x;
    let y;
    if (caret && inside(caret, frame)) {
        x = caret.x - size.width / 2;
        y = caret.y + caret.height + GAP;
        if (y + size.height > frame.y + frame.height - GAP)
            y = caret.y - size.height - GAP;
    } else {
        x = frame.x + (frame.width - size.width) / 2;
        y = frame.y + frame.height - size.height - BOTTOM_INSET;
    }
    return {
        x: Math.round(clamp(x, area.x + GAP, area.x + area.width - size.width - GAP)),
        y: Math.round(clamp(y, area.y + GAP, area.y + area.height - size.height - GAP)),
    };
}

/** The preview's action for a key, by keysym name and modifiers. */
export function previewAction(name, {control = false, alt = false, superKey = false} = {}) {
    if (alt || superKey)
        return null;
    switch (name) {
    case 'Return':
    case 'KP_Enter':
        return control ? null : 'replace';
    case 'Escape':
        return 'cancel';
    case 'c':
    case 'C':
        return 'copy';
    default:
        return null;
    }
}
