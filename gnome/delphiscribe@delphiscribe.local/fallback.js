// Voice editing in apps that share no field text, such as Electron and
// Chromium apps without accessibility text. The target comes from the Wayland
// primary selection, which reflects the app's current selection and leaves the
// clipboard alone. This module has no GNOME imports so Node can test it.

/** How long to wait for the app to hand over the primary selection. */
export const PRIMARY_TIMEOUT_MS = 300;
/** How long an app may take to publish a selection made with Shift+Left. */
export const PRIMARY_SETTLE_MS = 600;
export const PRIMARY_POLL_MS = 30;

// Chip messages. Each fits two lines of the chip.
export const MESSAGES = {
    unreadable: 'Can’t read this field. Select the text and try again.',
    nothing: 'Nothing to edit. Select text or dictate first.',
    noSelection: 'Can’t read the selection here. Try selecting it again.',
    notReplaced: 'Not replaced. Copy it from the notification.',
    notInserted: 'Not inserted. Copy it from the notification.',
};

/**
 * Decide where the edit target comes from when the field is unreadable.
 *
 * `primary` describes the latest primary selection change: the window that
 * was focused, the focus revision and its generation. `last` describes the
 * last insertion: window, focus revision, the primary generation at that time,
 * and the inserted text. `now` is the focused window and focus revision.
 *
 * Returns 'selection' when the user selected text in this window without
 * focus moving since, and more recently than the last insertion; 'last' when
 * the last insertion was in this window with focus unchanged; otherwise null.
 */
export function fallbackPlan({primary, last, now}) {
    const selection = Boolean(primary) && primary.window === now.window &&
        primary.focusRevision === now.focusRevision;
    const dictation = Boolean(last) && last.window === now.window &&
        last.focusRevision === now.focusRevision && Boolean(last.text?.trim());
    if (selection && (!dictation || primary.generation > last.primaryGeneration))
        return 'selection';
    if (dictation)
        return 'last';
    return null;
}

/** The text the last-dictation fallback selects: the insertion without leading spaces. */
export function lastTarget(inserted) {
    return (inserted ?? '').trimStart();
}

/**
 * After Shift+Left: the app published a new primary selection, and it is
 * exactly the inserted text. Anything else means the caret moved or the user
 * typed, so the selection must be collapsed and nothing edited.
 */
export function lastSelectionMatches({inserted, primaryText, generationBefore, generationAfter}) {
    const target = lastTarget(inserted);
    return generationAfter > generationBefore && target.length > 0 && primaryText === target;
}

/**
 * Before replacing: the same window is focused with no focus change since the
 * target was read, and the primary selection still holds exactly the target.
 */
export function selectionStillValid({target, primaryText, window, focusRevision}) {
    return Boolean(target) && window === target.window && focusRevision === target.focusRevision &&
        typeof primaryText === 'string' && primaryText.length > 0 && primaryText === target.text;
}
