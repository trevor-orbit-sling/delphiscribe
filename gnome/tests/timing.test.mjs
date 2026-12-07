// Run with: node --test gnome/tests
import assert from 'node:assert/strict';
import {test} from 'node:test';

import {
    RETURN_WAIT_US, afterRelease, returnDeadline, waitForTarget,
} from '../delphiscribe@delphiscribe.local/timing.js';

// A fake clock in microseconds; sleeping advances it instantly.
function fakeSession({readyAt = Infinity, resumeEnabled = true, returnBy = 0, liveUntil = Infinity} = {}) {
    const session = {clock: 0, waited: 0, returnBy, resumeEnabled, interrupted: false};
    session.options = {
        isLive: () => session.clock < liveUntil,
        isReady: () => session.clock >= readyAt,
        canResume: () => session.resumeEnabled,
        deadline: () => session.returnBy,
        now: () => session.clock,
        sleep: async ms => {
            session.clock += ms * 1000;
            session.waited += ms * 1000;
        },
        onWaiting: () => { session.interrupted = true; },
    };
    return session;
}

test('a focused target is ready without waiting', async () => {
    const session = fakeSession({readyAt: 0});
    assert.equal(await waitForTarget(session.options), true);
    assert.equal(session.waited, 0);
    assert.equal(session.interrupted, false);
});

test('a lost window gives up about one second after Finish', async () => {
    const session = fakeSession({returnBy: returnDeadline(0)});
    assert.equal(await waitForTarget(session.options), false);
    assert.equal(session.waited, RETURN_WAIT_US);
    assert.ok(RETURN_WAIT_US <= 1_000_000);
    assert.equal(session.interrupted, true);
});

test('repeated checks share one deadline', async () => {
    const session = fakeSession({returnBy: returnDeadline(0)});
    for (let i = 0; i < 3; i++)
        assert.equal(await waitForTarget(session.options), false);
    assert.equal(session.waited, RETURN_WAIT_US);
});

test('a window that comes back before the deadline is used', async () => {
    const session = fakeSession({readyAt: 300_000, returnBy: returnDeadline(0)});
    assert.equal(await waitForTarget(session.options), true);
    assert.ok(session.waited >= 300_000 && session.waited < 350_000);
});

test('without resume permission a lost window fails at once', async () => {
    const session = fakeSession({resumeEnabled: false, returnBy: returnDeadline(0)});
    assert.equal(await waitForTarget(session.options), false);
    assert.equal(session.waited, 0);
    assert.equal(session.interrupted, true);
});

test('while the key is held there is no deadline yet', async () => {
    const session = fakeSession({readyAt: 5_000_000});
    assert.equal(await waitForTarget(session.options), true);
    assert.ok(session.waited >= 5_000_000);
});

test('the deadline set at Finish ends a wait that began while recording', async () => {
    const session = fakeSession();
    const sleep = session.options.sleep;
    session.options.sleep = async ms => {
        await sleep(ms);
        if (session.clock >= 2_000_000 && !session.returnBy)
            session.returnBy = returnDeadline(session.clock);
    };
    assert.equal(await waitForTarget(session.options), false);
    assert.ok(session.clock <= 2_000_000 + 40_000 + RETURN_WAIT_US);
});

test('an ended session stops waiting', async () => {
    const session = fakeSession({liveUntil: 200_000});
    assert.equal(await waitForTarget(session.options), false);
    assert.ok(session.clock < 250_000);
});

test('timings read relative to the key release', () => {
    assert.equal(afterRelease(0, 5_000_000), 'while recording');
    assert.equal(afterRelease(1_000_000, 1_234_400), '234 ms after release');
});
