// Run with: node --test gnome/tests
import assert from 'node:assert/strict';
import {test} from 'node:test';

import {KeyGesture, TAP_MAX_MS, classifyPress, keyLabel} from '../delphiscribe@delphiscribe.local/hotkeys.js';

const DICTATION = 1;
const EDIT = 2;
const PEDAL = 3;

test('a press shorter than the threshold is a tap', () => {
    assert.equal(classifyPress(0), 'tap');
    assert.equal(classifyPress(TAP_MAX_MS - 1), 'tap');
    assert.equal(classifyPress(TAP_MAX_MS), 'hold');
    assert.equal(classifyPress(2000), 'hold');
});

test('holding the key is push-to-talk', () => {
    const keys = new KeyGesture();
    assert.equal(keys.press(DICTATION, 1000), 'start');
    assert.equal(keys.release(DICTATION, 1000 + TAP_MAX_MS + 50), 'stop');
    assert.equal(keys.state, 'idle');
    assert.equal(keys.press(DICTATION, 5000), 'start');
});

test('a tap starts a recording that the next tap stops', () => {
    const keys = new KeyGesture();
    assert.equal(keys.press(DICTATION, 0), 'start');
    assert.equal(keys.release(DICTATION, 120), 'latch');
    // Still recording: a long pause does nothing.
    assert.equal(keys.release(DICTATION, 9000), 'ignore');
    assert.equal(keys.press(DICTATION, 10_000), 'stop');
    // Releasing the stopping press must not start or latch anything.
    assert.equal(keys.release(DICTATION, 10_100), 'ignore');
    assert.equal(keys.state, 'idle');
    assert.equal(keys.press(DICTATION, 11_000), 'start');
});

test('the stopping press can be held without starting again', () => {
    const keys = new KeyGesture();
    keys.press(EDIT, 0);
    keys.release(EDIT, 100);
    assert.equal(keys.press(EDIT, 3000), 'stop');
    assert.equal(keys.release(EDIT, 6000), 'ignore');
    assert.equal(keys.state, 'idle');
});

test('the other key stops a tapped recording but cannot start a second one', () => {
    const keys = new KeyGesture();
    keys.press(EDIT, 0);
    // While the edit key is held, the dictation key is ignored.
    assert.equal(keys.press(DICTATION, 50), 'ignore');
    assert.equal(keys.release(DICTATION, 80), 'ignore');
    assert.equal(keys.release(EDIT, 100), 'latch');
    assert.equal(keys.press(DICTATION, 2000), 'stop');
    assert.equal(keys.release(EDIT, 2050), 'ignore');
    assert.equal(keys.release(DICTATION, 2100), 'ignore');
    assert.equal(keys.state, 'idle');
});

test('a toggle-only key starts and stops on presses', () => {
    const keys = new KeyGesture();
    assert.equal(keys.press(PEDAL, 0, {toggleOnly: true}), 'start');
    assert.equal(keys.release(PEDAL, 2000), 'ignore');
    assert.equal(keys.press(PEDAL, 3000, {toggleOnly: true}), 'stop');
    assert.equal(keys.state, 'idle');
});

test('a reset while the key is down ignores its release', () => {
    const keys = new KeyGesture();
    keys.press(DICTATION, 0);
    keys.reset();
    assert.equal(keys.release(DICTATION, 50), 'ignore');
    assert.equal(keys.press(DICTATION, 100), 'start');
});

test('key labels read like the keyboard', () => {
    assert.equal(keyLabel('Scroll_Lock'), 'Scroll Lock');
    assert.equal(keyLabel('F9'), 'F9');
    assert.equal(keyLabel('<Control><Alt>e'), 'Ctrl+Alt+E');
    assert.equal(keyLabel('<Primary><Shift>Page_Up'), 'Ctrl+Shift+Page Up');
    assert.equal(keyLabel(''), '');
    assert.equal(keyLabel(undefined), '');
});
