// Run with: node --test gnome/tests/*.test.mjs
import assert from 'node:assert/strict';
import {test} from 'node:test';

import {
    MESSAGES, fallbackPlan, lastSelectionMatches, lastTarget, selectionStillValid,
} from '../delphiscribe@delphiscribe.local/fallback.js';

const chat = 'chat window';
const other = 'other window';

test('a fresh selection in this window is edited', () => {
    const now = {window: chat, focusRevision: 7};
    const primary = {window: chat, focusRevision: 7, generation: 12};
    assert.equal(fallbackPlan({primary, last: null, now}), 'selection');
});

test('a selection made before focus moved is not trusted', () => {
    const now = {window: chat, focusRevision: 8};
    assert.equal(fallbackPlan({primary: {window: chat, focusRevision: 7, generation: 3}, last: null, now}), null);
    assert.equal(fallbackPlan({primary: {window: other, focusRevision: 8, generation: 3}, last: null, now}), null);
});

test('the last dictation is used when no newer selection exists', () => {
    const now = {window: chat, focusRevision: 7};
    const last = {window: chat, focusRevision: 7, primaryGeneration: 12, text: ' Meet at three.'};
    // The primary selection is older than the insertion.
    assert.equal(fallbackPlan({primary: {window: chat, focusRevision: 7, generation: 12}, last, now}), 'last');
    assert.equal(fallbackPlan({primary: null, last, now}), 'last');
    // A selection made after the insertion wins.
    assert.equal(fallbackPlan({primary: {window: chat, focusRevision: 7, generation: 13}, last, now}), 'selection');
});

test('the last dictation needs the same window with focus unchanged', () => {
    const last = {window: chat, focusRevision: 7, primaryGeneration: 0, text: 'Hi'};
    assert.equal(fallbackPlan({primary: null, last, now: {window: chat, focusRevision: 8}}), null);
    assert.equal(fallbackPlan({primary: null, last, now: {window: other, focusRevision: 7}}), null);
    assert.equal(fallbackPlan({primary: null, last: {...last, text: '  '}, now: {window: chat, focusRevision: 7}}), null);
});

test('Shift+Left must select exactly the inserted text', () => {
    assert.equal(lastTarget(' Meet at three.'), 'Meet at three.');
    const base = {inserted: ' Meet at three.', generationBefore: 4, generationAfter: 5};
    assert.equal(lastSelectionMatches({...base, primaryText: 'Meet at three.'}), true);
    // The user typed after the dictation, so the selection is shifted.
    assert.equal(lastSelectionMatches({...base, primaryText: 'eet at three.!'}), false);
    // The app did not publish a new selection: the old one is stale.
    assert.equal(lastSelectionMatches({...base, generationAfter: 4, primaryText: 'Meet at three.'}), false);
    assert.equal(lastSelectionMatches({...base, primaryText: null}), false);
    assert.equal(lastSelectionMatches({...base, inserted: '   ', primaryText: ''}), false);
});

test('replacing needs the same window, focus and selected text', () => {
    const target = {window: chat, focusRevision: 7, text: 'old words'};
    const ok = {target, primaryText: 'old words', window: chat, focusRevision: 7};
    assert.equal(selectionStillValid(ok), true);
    assert.equal(selectionStillValid({...ok, primaryText: 'old word'}), false);
    assert.equal(selectionStillValid({...ok, primaryText: null}), false);
    assert.equal(selectionStillValid({...ok, window: other}), false);
    assert.equal(selectionStillValid({...ok, focusRevision: 8}), false);
    assert.equal(selectionStillValid({...ok, target: null}), false);
});

test('chip messages are short enough for two lines', () => {
    for (const message of Object.values(MESSAGES))
        assert.ok([...message].length <= 60, message);
});
