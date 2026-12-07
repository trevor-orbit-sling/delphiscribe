import {strict as assert} from 'node:assert';
import {test} from 'node:test';
import {contextForTab, profileForUrl} from './profile.mjs';

test('exact allowed origins get the intended mode', () => {
    assert.equal(profileForUrl('https://mail.google.com/mail/u/0/#inbox'), 'email');
    assert.equal(profileForUrl('https://mail.google.com:443/something'), 'email');
    assert.equal(profileForUrl('https://mail.google.com.example.org/'), 'clean');
    assert.equal(profileForUrl('http://mail.google.com/'), 'clean');
    assert.equal(profileForUrl('https://claude.ai/new'), 'literal');
    assert.equal(profileForUrl('https://app.slack.com/client/T1/C1'), 'chat');
    assert.equal(profileForUrl('https://discord.com/channels/1/2'), 'chat');
    assert.equal(profileForUrl('https://slack.com/'), 'clean');
    assert.equal(profileForUrl(undefined), 'clean');
});

test('keep an opaque token for a refresh and rotate it on a destination change', () => {
    const first = contextForTab({id: 1, url: 'https://mail.google.com/'}, null, null);
    const refresh = contextForTab({id: 1, url: 'https://mail.google.com/'}, first, null);
    assert.deepEqual(first, refresh);
    assert.notEqual(contextForTab({id: 1, url: 'https://mail.google.com/'}, first, 1).token, first.token);
    assert.notEqual(contextForTab({id: 2, url: 'https://mail.google.com/'}, first, null).token, first.token);
});
