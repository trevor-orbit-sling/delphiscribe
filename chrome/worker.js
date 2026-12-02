import {contextForTab} from './profile.mjs';

const HOST = 'com.delphiscribe.context';
const ALARM = 'refresh-delphiscribe-context';
let pending = Promise.resolve();

function update(navigation = null) {
    pending = pending.catch(() => {}).then(async () => {
        const [tab] = await chrome.tabs.query({active: true, lastFocusedWindow: true});
        const {context} = await chrome.storage.session.get('context');
        const next = contextForTab(tab, context, navigation);
        await chrome.storage.session.set({context: next});
        // URL, title, and browser tab identifiers stay inside the Chrome worker.
        await chrome.runtime.sendNativeMessage(HOST, {profile: next.profile, token: next.token});
    }).catch(() => {
        // Chrome can start first. A tab event or the alarm retries the local host.
    });
}

async function initialize() {
    if (!await chrome.alarms.get(ALARM))
        await chrome.alarms.create(ALARM, {periodInMinutes: 0.5});
    update();
}

chrome.runtime.onInstalled.addListener(initialize);
chrome.runtime.onStartup.addListener(initialize);
chrome.windows.onFocusChanged.addListener(() => update());
chrome.tabs.onActivated.addListener(() => update());
chrome.tabs.onUpdated.addListener((tabId, change, tab) => {
    if (tab.active && (change.url || change.status === 'loading'))
        update(tabId);
});
chrome.alarms.onAlarm.addListener(alarm => {
    if (alarm.name === ALARM)
        update();
});

initialize().catch(() => {});
