// Timing rules for insertion. This module has no GNOME imports so Node can test it.

// After Finish returns, wait at most this long for a lost window to come back
// before offering the copy notice.
export const RETURN_WAIT_US = 1_000_000;
export const TARGET_POLL_MS = 40;

/**
 * Wait until the original window is focused again.
 *
 * Returns true when the target is ready, false when the session ended, resuming
 * is not allowed, or the deadline passed. A deadline of 0 means "not set yet":
 * while the key is held there is no limit, because the user may come back
 * before releasing. All calls for one session share one deadline, so the total
 * wait after Finish stays under RETURN_WAIT_US however many checks run.
 */
export async function waitForTarget({isLive, isReady, canResume, deadline, now, sleep, onWaiting}) {
    while (isLive()) {
        if (isReady())
            return true;
        onWaiting();
        const limit = deadline();
        const remaining = limit ? limit - now() : Infinity;
        if (!canResume() || remaining <= 0)
            break;
        await sleep(Math.max(1, Math.min(TARGET_POLL_MS, Math.ceil(remaining / 1000))));
    }
    return false;
}

export function returnDeadline(now) {
    return now + RETURN_WAIT_US;
}

export function elapsedMs(since, now) {
    return since ? Math.round((now - since) / 1000) : null;
}

export function afterRelease(since, now) {
    const elapsed = elapsedMs(since, now);
    return elapsed === null ? 'while recording' : `${elapsed} ms after release`;
}
