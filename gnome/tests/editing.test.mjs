// Run with: node --test gnome/tests
import assert from 'node:assert/strict';
import {test} from 'node:test';

import {
    chipPlacement, clip, editingLabel, escapeMarkup, graphemeCount, insertedTip, previewAction,
} from '../delphiscribe@delphiscribe.local/editing.js';

test('the editing chip names what is being edited', () => {
    assert.equal(editingLabel('last', 0), 'Editing your last dictation…');
    assert.equal(editingLabel('selection', 1), 'Editing 1 selected word…');
    assert.equal(editingLabel('selection', 12), 'Editing 12 selected words…');
    assert.equal(insertedTip('Scroll Lock'), '✓ Inserted · Edit Scroll Lock · Undo Ctrl+Z');
    assert.equal(insertedTip(''), '✓ Inserted · Undo Ctrl+Z');
});

test('selection steps count graphemes, not code units', () => {
    assert.equal(graphemeCount('Meet at three.'), 14);
    assert.equal(graphemeCount('café'), 4);
    assert.equal(graphemeCount('café'), 4);
    assert.equal(graphemeCount('👍🏽 ok'), 4);
    assert.equal(graphemeCount('a\nb'), 3);
    assert.equal(graphemeCount(''), 0);
});

test('long text is clipped for display only', () => {
    assert.equal(clip('  short  '), 'short');
    const long = 'a'.repeat(500) + 'b'.repeat(500);
    const shown = clip(long, 100);
    assert.ok([...shown].length <= 103);
    assert.ok(shown.startsWith('aaa'));
    assert.ok(shown.endsWith('bbb'));
    assert.ok(shown.includes(' … '));
});

test('markup is escaped', () => {
    assert.equal(escapeMarkup('<b>Tom & "Jo"</b>'), '&lt;b&gt;Tom &amp; &quot;Jo&quot;&lt;/b&gt;');
});

const frame = {x: 100, y: 100, width: 800, height: 600};
const monitor = {x: 0, y: 0, width: 1920, height: 1080};
const size = {width: 200, height: 30};

test('the chip sits under the caret when the caret is known', () => {
    const caret = {x: 400, y: 300, width: 2, height: 18};
    assert.deepEqual(chipPlacement({frame, caret, size, monitor}), {x: 300, y: 328});
});

test('the chip goes above a caret near the bottom of the window', () => {
    const caret = {x: 400, y: 680, width: 2, height: 18};
    assert.deepEqual(chipPlacement({frame, caret, size, monitor}), {x: 300, y: 640});
});

test('without a caret the chip sits at the bottom centre of the window', () => {
    assert.deepEqual(chipPlacement({frame, caret: null, size, monitor}), {x: 400, y: 642});
    // A caret outside the window is ignored.
    const elsewhere = {x: 1500, y: 900, width: 2, height: 18};
    assert.deepEqual(chipPlacement({frame, caret: elsewhere, size, monitor}), {x: 400, y: 642});
});

test('the chip stays on the monitor', () => {
    const caret = {x: 105, y: 150, width: 2, height: 18};
    const edge = {x: 0, y: 0, width: 800, height: 600};
    assert.deepEqual(chipPlacement({frame: edge, caret: {...caret, x: 5}, size, monitor: edge}), {x: 10, y: 178});
});

test('preview keys map to actions without stealing shortcuts', () => {
    assert.equal(previewAction('Return'), 'replace');
    assert.equal(previewAction('KP_Enter'), 'replace');
    assert.equal(previewAction('Return', {control: true}), null);
    assert.equal(previewAction('Escape'), 'cancel');
    assert.equal(previewAction('c'), 'copy');
    assert.equal(previewAction('c', {control: true}), 'copy');
    assert.equal(previewAction('c', {superKey: true}), null);
    assert.equal(previewAction('x'), null);
});
